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
    vaultKey: randomBytes(32),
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
    await cloud.stop();
    cloud = await startCloud({ ...config, port: 0 });
    base = `http://localhost:${cloud.port}`;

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
