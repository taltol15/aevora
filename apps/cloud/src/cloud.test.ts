import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createServer, type Server } from "node:http";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { randomBytes, randomUUID } from "node:crypto";
import WebSocket from "ws";
import { Y, encodeSyncStep1, encodeUpdate, handleMessage, readFiles, applyFilesDiff } from "@aevora/sync";
import { writeFile } from "@aevora/core";
import { loadConfig, type CloudConfig } from "./config.js";
import { startCloud } from "./main.js";
import { createSession } from "./sessions.js";
import { decryptSecret, encryptSecret } from "./vault.js";
import { SYNC_PROTOCOL } from "./sync-hub.js";
import { verifyPackageSignature, type AppPackage } from "@aevora/sdk";

type Cloud = Awaited<ReturnType<typeof startCloud>>;

const ORIGIN = "http://localhost:5173";
let dataDir: string;
let upstream: Server;
let upstreamSeen: { path: string; key: string | undefined; auth: string | undefined; body: string }[] = [];
let config: CloudConfig;
let cloud: Cloud;
let base: string;

async function makeUser(name = "Tal") {
  const id = randomUUID();
  await cloud.db.query("INSERT INTO users (id, name) VALUES ($1, $2)", [id, name]);
  const token = await createSession(cloud.db, id, "Test laptop");
  return { id, token };
}

const api = (path: string, init: RequestInit & { token?: string } = {}) =>
  fetch(base + path, {
    ...init,
    headers: {
      origin: ORIGIN,
      "content-type": "application/json",
      ...(init.token ? { authorization: `Bearer ${init.token}` } : {}),
      ...(init.headers as Record<string, string>),
    },
  });

/** A minimal Aevora Sync client over a real WebSocket. */
function connect(token: string) {
  const doc = new Y.Doc();
  const ws = new WebSocket(`${base.replace("http", "ws")}/api/sync`, [SYNC_PROTOCOL, token]);
  ws.binaryType = "arraybuffer";
  let synced!: () => void;
  const ready = new Promise<void>((r) => (synced = r));
  ws.on("open", () => ws.send(encodeSyncStep1(doc)));
  ws.on("message", (data: ArrayBuffer) => {
    const r = handleMessage(doc, new Uint8Array(data), "remote");
    if (r.reply) ws.send(r.reply);
    if (r.caughtUp) synced();
  });
  doc.on("update", (u: Uint8Array, origin: unknown) => {
    if (origin !== "remote" && ws.readyState === ws.OPEN) ws.send(encodeUpdate(u));
  });
  const closed = new Promise<number>((r) => ws.on("close", (code) => r(code)));
  return { doc, ws, ready, closed };
}

const until = async (check: () => boolean, ms = 3000) => {
  const start = Date.now();
  while (!check()) {
    if (Date.now() - start > ms) throw new Error("timed out");
    await new Promise((r) => setTimeout(r, 20));
  }
};

beforeAll(async () => {
  dataDir = mkdtempSync(join(tmpdir(), "aevora-cloud-"));
  upstream = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      upstreamSeen.push({ path: req.url ?? "", key: req.headers["x-api-key"] as string, auth: req.headers.authorization, body });
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ ok: true }));
    });
  });
  await new Promise<void>((r) => upstream.listen(0, r));
  const up = `http://localhost:${(upstream.address() as { port: number }).port}`;
  // Set AEVORA_TEST_DATABASE_URL to run the same suite against real PostgreSQL.
  config = loadConfig({
    AEVORA_UPSTREAM_ANTHROPIC: up,
    AEVORA_UPSTREAM_OPENAI: `${up}/v1`,
    DATABASE_URL: process.env.AEVORA_TEST_DATABASE_URL,
  }, {
    port: 0,
    dataDir,
    origins: [ORIGIN],
    // Fixed so repeated runs against the same PostgreSQL can decrypt server secrets.
    vaultKey: Buffer.alloc(32, 7),
  });
  cloud = await startCloud(config);
  base = `http://localhost:${cloud.port}`;
});

afterAll(async () => {
  await cloud.stop();
  upstream.close();
  rmSync(dataDir, { recursive: true, force: true });
});

describe("health", () => {
  it("never lets API answers be cached", async () => {
    const res = await api("/api/health");
    expect(res.headers.get("cache-control")).toBe("no-store");
    expect((await api("/api/id/me")).headers.get("cache-control")).toBe("no-store");
  });

  it("reports which database it runs on", async () => {
    const r = await (await api("/api/health")).json() as any;
    expect(r).toMatchObject({ ok: true, db: process.env.AEVORA_TEST_DATABASE_URL ? "postgres" : "pglite" });
  });
});

describe("Aevora ID", () => {
  it("issues passkey options only to allowed origins", async () => {
    const ok = await api("/api/id/register/options", { method: "POST", body: JSON.stringify({ name: "Tal" }) });
    const body = await ok.json() as any;
    expect(body.options.rp).toEqual({ name: "Aevora", id: "localhost" });
    expect(body.options.authenticatorSelection.residentKey).toBe("required");
    const bad = await api("/api/id/register/options", {
      method: "POST",
      body: JSON.stringify({ name: "x" }),
      headers: { origin: "https://evil.example" },
    });
    expect(bad.status).toBe(403);
  });

  it("rejects an expired or unknown sign-up flow", async () => {
    const r = await api("/api/id/register/verify", { method: "POST", body: JSON.stringify({ flowId: "nope", response: {} }) });
    expect(r.status).toBe(400);
  });

  it("requires a session for /me", async () => {
    expect((await api("/api/id/me")).status).toBe(401);
    expect((await api("/api/id/me", { token: "aev_forged" })).status).toBe(401);
  });

  it("links a second device with a single-use code and can sign it out", async () => {
    const { token } = await makeUser("Tal");
    const { code } = await (await api("/api/id/link", { method: "POST", token })).json() as any;
    expect(code).toMatch(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/);

    const claim = await api("/api/id/link/claim", { method: "POST", body: JSON.stringify({ code: code.toLowerCase(), device: "Phone" }) });
    const phone = await claim.json() as any;
    expect(phone.user.name).toBe("Tal");

    const reuse = await api("/api/id/link/claim", { method: "POST", body: JSON.stringify({ code, device: "Thief" }) });
    expect(reuse.status).toBe(400);

    const me = await (await api("/api/id/me", { token })).json() as any;
    expect(me.devices.map((d: { device: string }) => d.device).sort()).toEqual(["Phone", "Test laptop"]);
    const phoneDevice = me.devices.find((d: { device: string }) => d.device === "Phone");
    expect((await api(`/api/id/devices/${phoneDevice.id}`, { method: "DELETE", token })).status).toBe(200);
    expect((await api("/api/id/me", { token: phone.token })).status).toBe(401);
  });

  it("rate-limits code guessing", async () => {
    const statuses: number[] = [];
    for (let i = 0; i < 12; i++) {
      const r = await api("/api/id/link/claim", { method: "POST", body: JSON.stringify({ code: "AAAA-AAAA" }) });
      statuses.push(r.status);
    }
    expect(statuses).toContain(429);
  });
});

describe("vault and AI relay", () => {
  it("encrypts with AES-GCM bound to owner and provider", () => {
    const key = randomBytes(32);
    const { iv, ciphertext } = encryptSecret(key, "sk-ant-secret", "aevora-vault:u1:anthropic");
    expect(Buffer.from(ciphertext).toString()).not.toContain("secret");
    expect(decryptSecret(key, iv, ciphertext, "aevora-vault:u1:anthropic")).toBe("sk-ant-secret");
    expect(() => decryptSecret(key, iv, ciphertext, "aevora-vault:u2:anthropic")).toThrow();
  });

  it("stores keys without ever returning them, and relays with the real key", async () => {
    const { id, token } = await makeUser("Vault user");
    const put = await api("/api/vault/anthropic", { method: "PUT", token, body: JSON.stringify({ apiKey: "sk-ant-real-key-1234" }) });
    expect(await put.json() as any).toEqual({ ok: true, hint: "…1234" });

    const list = await (await api("/api/vault", { token })).text();
    expect(list).not.toContain("sk-ant-real");
    const stored = await cloud.db.query<{ ciphertext: Uint8Array }>("SELECT ciphertext FROM vault WHERE user_id = $1", [id]);
    expect(Buffer.from(stored[0]!.ciphertext).toString()).not.toContain("sk-ant-real");

    upstreamSeen = [];
    const relayed = await fetch(`${base}/api/ai/anthropic/v1/messages`, {
      method: "POST",
      headers: { "x-api-key": token, "content-type": "application/json", "anthropic-version": "2023-06-01", cookie: "secret=1" },
      body: JSON.stringify({ model: "claude-opus-5-5" }),
    });
    expect(relayed.status).toBe(200);
    expect(upstreamSeen[0]).toMatchObject({ path: "/v1/messages", key: "sk-ant-real-key-1234" });
    expect(upstreamSeen[0]!.body).toContain("claude-opus-5-5");

    // Some SDKs send the key as a bearer token instead.
    upstreamSeen = [];
    const viaBearer = await fetch(`${base}/api/ai/anthropic/v1/messages`, {
      method: "POST",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: "{}",
    });
    expect(viaBearer.status).toBe(200);
    expect(upstreamSeen[0]!.key).toBe("sk-ant-real-key-1234");
    expect(upstreamSeen[0]!.auth).toBeUndefined();

    const anon = await fetch(`${base}/api/ai/anthropic/v1/messages`, { method: "POST", headers: { "x-api-key": "sk-ant-guess" } });
    expect(anon.status).toBe(401);
    const noKey = await fetch(`${base}/api/ai/openai/chat/completions`, { method: "POST", headers: { authorization: `Bearer ${token}` } });
    expect(noKey.status).toBe(401);
  });
});

describe("Aevora Sync", () => {
  it("refuses sockets without a valid session", async () => {
    const ws = new WebSocket(`${base.replace("http", "ws")}/api/sync`, [SYNC_PROTOCOL, "aev_nope"]);
    const result = await new Promise<string>((r) => {
      ws.on("open", () => r("open"));
      ws.on("error", () => r("rejected"));
    });
    expect(result).toBe("rejected");
  });

  it("syncs live between devices, isolates users, and persists across restarts", async () => {
    const tal = await makeUser("Tal");
    const other = await makeUser("Someone else");
    const laptop = connect(tal.token);
    const phone = connect(tal.token);
    const stranger = connect(other.token);
    await Promise.all([laptop.ready, phone.ready, stranger.ready]);

    const tree = writeFile({}, "/Notes/plan.md", "ship Aevora", 1);
    laptop.doc.transact(() => applyFilesDiff(laptop.doc, {}, tree));
    await until(() => readFiles(phone.doc)["/Notes/plan.md"]?.content === "ship Aevora");
    expect(readFiles(stranger.doc)).toEqual({});

    for (const c of [laptop, phone, stranger]) c.ws.close();
    await new Promise((r) => setTimeout(r, 200));

    // Restart the whole server on the same data directory.
    const keyBefore = (await (await api("/api/store/key")).json() as any).publicKey;
    await cloud.stop();
    cloud = await startCloud({ ...config, port: 0 });
    base = `http://localhost:${cloud.port}`;

    // The Store signing key lives in the database, so devices' pinned key stays valid.
    expect((await (await api("/api/store/key")).json() as any).publicKey).toBe(keyBefore);

    const tablet = connect(tal.token);
    await tablet.ready;
    expect(readFiles(tablet.doc)["/Notes/plan.md"]?.content).toBe("ship Aevora");
    tablet.ws.close();
  });

  it("disconnects a device that was signed out elsewhere", async () => {
    const { token } = await makeUser("Tal");
    const device = connect(token);
    await device.ready;
    await api("/api/id/logout", { method: "POST", token });
    await cloud.hub.dropRevokedSessions();
    expect(await device.closed).toBe(4001);
  });
});

describe("Aevora Store", () => {
  const pkg = (id: string, version: string, extra: Partial<AppPackage["manifest"]> = {}): AppPackage => ({
    format: "aevora-app@1",
    manifest: {
      id, name: "My App", version, icon: "🚀", description: "Does things", category: "fun", author: "Tester",
      permissions: ["storage"], ...extra,
    },
    html: `<p>${id} ${version}</p>`,
  });

  it("lists the official example apps", async () => {
    const r = await (await api("/api/store/apps")).json() as any;
    const ids = r.apps.map((a: { id: string }) => a.id);
    expect(ids).toEqual(expect.arrayContaining(["dev.aevora.calculator", "dev.aevora.habits", "dev.aevora.weather"]));
    expect(r.apps.find((a: { id: string }) => a.id === "dev.aevora.weather").permissions).toContain("network:api.open-meteo.com");
    expect(r.apps.every((a: { official: boolean }) => a.official)).toBe(true);
  });

  it("serves packages with a valid Store signature", async () => {
    const { publicKey } = await (await api("/api/store/key")).json() as any;
    const r = await (await api("/api/store/apps/dev.aevora.calculator/package")).json() as any;
    expect(await verifyPackageSignature(r.package, r.signature, publicKey)).toBe(true);
    expect(await verifyPackageSignature({ ...r.package, html: r.package.html + "<script>evil()</script>" }, r.signature, publicKey)).toBe(false);
  });

  it("lets a developer publish and update, and protects ids", async () => {
    const dev = await makeUser("Dev");
    const other = await makeUser("Other");
    const post = (token: string, body: unknown) => api("/api/store/apps", { method: "POST", token, body: JSON.stringify(body) });

    expect((await post(dev.token, pkg("com.dev.rocket", "1.0.0"))).status).toBe(200);
    expect((await post(dev.token, pkg("com.dev.rocket", "1.0.0"))).status).toBe(409);
    expect((await post(dev.token, pkg("com.dev.rocket", "1.1.0", { name: "Rocket" }))).status).toBe(200);
    expect((await post(other.token, pkg("com.dev.rocket", "2.0.0"))).status).toBe(403);
    expect((await post(other.token, pkg("dev.aevora.calculator", "9.0.0"))).status).toBe(403);
    expect((await api("/api/store/apps", { method: "POST", body: JSON.stringify(pkg("com.x.y", "1.0.0")) })).status).toBe(401);

    const bad = await post(dev.token, { ...pkg("com.dev.bad", "1.0.0"), manifest: { id: "nope" } });
    expect(bad.status).toBe(400);
    expect((await bad.json() as any).details.length).toBeGreaterThan(1);

    const detail = await (await api("/api/store/apps/com.dev.rocket")).json() as any;
    expect(detail.app).toMatchObject({ name: "Rocket", version: "1.1.0", official: false });
    expect(detail.versions.map((v: { version: string }) => v.version)).toEqual(["1.1.0", "1.0.0"]);
    const old = await (await api("/api/store/apps/com.dev.rocket/package?version=1.0.0")).json() as any;
    expect(old.package.html).toContain("1.0.0");

    const mine = await (await api("/api/store/mine", { token: dev.token })).json() as any;
    expect(mine.apps.map((a: { id: string }) => a.id)).toEqual(["com.dev.rocket"]);
    expect((await api("/api/store/apps/com.dev.rocket", { method: "DELETE", token: other.token })).status).toBe(403);
    expect((await api("/api/store/apps/com.dev.rocket", { method: "DELETE", token: dev.token })).status).toBe(200);
    expect((await api("/api/store/apps/com.dev.rocket")).status).toBe(404);
  });

  it("searches and filters", async () => {
    const byText = await (await api("/api/store/apps?q=weather")).json() as any;
    expect(byText.apps.map((a: { id: string }) => a.id)).toEqual(["dev.aevora.weather"]);
    const byCat = await (await api("/api/store/apps?category=productivity")).json() as any;
    expect(byCat.apps.every((a: { category: string }) => a.category === "productivity")).toBe(true);
    const injection = await api("/api/store/apps?q=%27%3B%20DROP%20TABLE%20store_apps%3B--");
    expect(injection.status).toBe(200);
  });

  it("counts installs once per user", async () => {
    const u = await makeUser("Installer");
    const before = (await (await api("/api/store/apps/dev.aevora.focus")).json() as any).app.installs;
    await api("/api/store/apps/dev.aevora.focus/installed", { method: "POST", token: u.token });
    await api("/api/store/apps/dev.aevora.focus/installed", { method: "POST", token: u.token });
    const after = (await (await api("/api/store/apps/dev.aevora.focus")).json() as any).app.installs;
    expect(after).toBe(before + 1);
  });
});

describe("files over HTTP (for the kernel)", () => {
  it("needs a session", async () => {
    expect((await api("/api/files")).status).toBe(401);
  });

  it("writes, lists, reads and deletes, live on synced devices", async () => {
    const u = await makeUser("Files");
    const device = connect(u.token);
    await device.ready;

    const put = await api("/api/files/content?path=/Kernel/note.txt", { method: "PUT", token: u.token, body: "from the kernel", headers: { "content-type": "text/plain" } });
    expect(put.status).toBe(200);
    // The connected device sees it without asking.
    await until(() => readFiles(device.doc)["/Kernel/note.txt"]?.content === "from the kernel");

    const list = (await (await api("/api/files", { token: u.token })).json()) as { files: { path: string; size: number; modified: number }[] };
    expect(list.files).toEqual([expect.objectContaining({ path: "/Kernel/note.txt", size: 15 })]);
    expect(list.files[0]!.modified).toBeGreaterThan(Date.now() - 60_000);

    // Edits from the device come back over HTTP.
    device.doc.transact(() => applyFilesDiff(device.doc, readFiles(device.doc), writeFile(readFiles(device.doc), "/Kernel/note.txt", "edited on the laptop")));
    let text = "";
    for (let i = 0; i < 50 && text !== "edited on the laptop"; i++) {
      text = await (await api("/api/files/content?path=/Kernel/note.txt", { token: u.token })).text();
      await new Promise((r) => setTimeout(r, 20));
    }
    expect(text).toBe("edited on the laptop");

    expect((await api("/api/files/content?path=/Kernel/note.txt", { method: "DELETE", token: u.token })).status).toBe(200);
    await until(() => !("/Kernel/note.txt" in readFiles(device.doc)));
    expect((await api("/api/files/content?path=/Kernel/note.txt", { token: u.token })).status).toBe(404);
    device.ws.close();
  });

  it("keeps users apart and refuses bad paths", async () => {
    const a = await makeUser("A");
    const b = await makeUser("B");
    await api("/api/files/content?path=/secret.txt", { method: "PUT", token: a.token, body: "a's" });
    expect((await api("/api/files/content?path=/secret.txt", { token: b.token })).status).toBe(404);
    for (const bad of ["", "/", "/../etc/passwd", "/a/../../b"]) {
      expect((await api(`/api/files/content?path=${encodeURIComponent(bad)}`, { token: a.token })).status).toBe(400);
    }
  });

  it("works without any device connected, and saves", async () => {
    const u = await makeUser("Offline");
    await api("/api/files/content?path=/solo.txt", { method: "PUT", token: u.token, body: "kept" });
    const text = await (await api("/api/files/content?path=/solo.txt", { token: u.token })).text();
    expect(text).toBe("kept");
    const saved = await cloud.db.query<{ n: number }>("SELECT count(*)::int AS n FROM docs WHERE user_id = $1", [u.id]);
    expect(saved[0]!.n).toBe(1);
  });
});

describe("live files (for the kernel)", () => {
  function live(token: string, folder = "/Kernel") {
    const ws = new WebSocket(`${base.replace("http", "ws")}/api/files/live?folder=${encodeURIComponent(folder)}`, { headers: { authorization: `Bearer ${token}` } });
    const inbox: any[] = [];
    ws.on("message", (d) => inbox.push(JSON.parse(d.toString())));
    const opened = new Promise<void>((resolve, reject) => {
      ws.on("open", () => resolve());
      ws.on("unexpected-response", (_req, res) => reject(new Error(String(res.statusCode))));
      ws.on("error", reject);
    });
    return { ws, inbox, opened };
  }

  it("refuses without a session", async () => {
    await expect(live("nope").opened).rejects.toThrow("401");
  });

  it("sends a snapshot, then changes both ways, without echoes or other folders", async () => {
    const u = await makeUser("Live");
    await api("/api/files/content?path=/Kernel/a.txt", { method: "PUT", token: u.token, body: "first" });
    await api("/api/files/content?path=/Docs/private.txt", { method: "PUT", token: u.token, body: "not for the kernel" });
    const device = connect(u.token);
    await device.ready;
    const k = live(u.token);
    await k.opened;
    await until(() => k.inbox.length > 0);
    expect(k.inbox[0]).toEqual({ type: "snapshot", files: [expect.objectContaining({ path: "/Kernel/a.txt", content: "first" })] });

    // Kernel → everyone else, live.
    k.ws.send(JSON.stringify({ type: "put", path: "/Kernel/b.txt", content: "from the kernel" }));
    await until(() => readFiles(device.doc)["/Kernel/b.txt"]?.content === "from the kernel");
    // Device → kernel, live.
    device.doc.transact(() => applyFilesDiff(device.doc, readFiles(device.doc), writeFile(readFiles(device.doc), "/Kernel/a.txt", "edited on the laptop")));
    await until(() => k.inbox.some((m) => m.type === "put" && m.path === "/Kernel/a.txt" && m.content === "edited on the laptop"));
    // Deletions both ways.
    k.ws.send(JSON.stringify({ type: "delete", path: "/Kernel/b.txt" }));
    await until(() => !("/Kernel/b.txt" in readFiles(device.doc)));
    await api("/api/files/content?path=/Kernel/a.txt", { method: "DELETE", token: u.token });
    await until(() => k.inbox.some((m) => m.type === "delete" && m.path === "/Kernel/a.txt"));
    // Other folders stay private, and the kernel never hears its own changes back.
    await api("/api/files/content?path=/Docs/private.txt", { method: "PUT", token: u.token, body: "changed" });
    await new Promise((r) => setTimeout(r, 100));
    expect(k.inbox.some((m) => m.path?.startsWith("/Docs"))).toBe(false);
    expect(k.inbox.some((m) => m.path === "/Kernel/b.txt")).toBe(false);
    // Writing outside its folder is refused.
    k.ws.send(JSON.stringify({ type: "put", path: "/Docs/private.txt", content: "overwritten" }));
    await until(() => k.inbox.some((m) => m.type === "error"));
    expect(await (await api("/api/files/content?path=/Docs/private.txt", { token: u.token })).text()).toBe("changed");
    k.ws.close();
    device.ws.close();
  });
});
