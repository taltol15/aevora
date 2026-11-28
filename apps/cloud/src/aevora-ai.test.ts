import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createServer, type Server } from "node:http";
import { randomUUID } from "node:crypto";
import { loadConfig } from "./config.js";
import { startCloud } from "./main.js";
import { createSession } from "./sessions.js";
import { costMicros } from "./aevora-ai.js";

type Cloud = Awaited<ReturnType<typeof startCloud>>;
const ORIGIN = "http://localhost:5173";
let upstream: Server;
let seen: { key?: string; beta?: string; body: Record<string, unknown> }[] = [];
let cloud: Cloud;
let base: string;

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

async function makeUser(name: string, role: "owner" | "member") {
  const id = randomUUID();
  await cloud.db.query("INSERT INTO users (id, name, role) VALUES ($1, $2, $3)", [id, name, role]);
  return { id, token: await createSession(cloud.db, id, "Test") };
}

const ask = (token: string, body: Record<string, unknown>) =>
  api("/api/ai/aevora/v1/messages", {
    method: "POST",
    headers: { "x-api-key": token, "anthropic-version": "2023-06-01" },
    body: JSON.stringify({ max_tokens: 1000, messages: [{ role: "user", content: "hi" }], ...body }),
  });

beforeAll(async () => {
  upstream = createServer((req, res) => {
    let raw = "";
    req.on("data", (c) => (raw += c));
    req.on("end", () => {
      const body = JSON.parse(raw);
      seen.push({ key: req.headers["x-api-key"] as string, beta: req.headers["anthropic-beta"] as string, body });
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({
        id: "msg", type: "message", role: "assistant", model: body.model, stop_reason: "end_turn",
        content: [{ type: "text", text: "hello" }], usage: { input_tokens: 1000, output_tokens: 500 },
      }));
    });
  });
  await new Promise<void>((r) => upstream.listen(0, r));
  const up = `http://localhost:${(upstream.address() as { port: number }).port}`;
  const config = loadConfig(
    { AEVORA_UPSTREAM_ANTHROPIC: up, AEVORA_SEED_DIR: "none" },
    { port: 0, dataDir: "memory://", origins: [ORIGIN], vaultKey: Buffer.alloc(32, 3), registration: "invite" },
  );
  config.ai = { ...config.ai, anthropicKey: "sk-ant-server-key", memberDailyUsd: 0.001, ownerDailyUsd: 1, monthlyUsd: 1 };
  cloud = await startCloud(config);
  base = `http://localhost:${cloud.port}`;
});

afterAll(async () => {
  await cloud.stop();
  upstream.close();
});

describe("pricing", () => {
  it("meters cost from real usage", () => {
    expect(costMicros("claude-opus-5-5", { input_tokens: 1000, output_tokens: 500 })).toBe(14000); // $0.014
    expect(costMicros("claude-haiku-5-5", { input_tokens: 1000, output_tokens: 500 })).toBe(350);
    expect(costMicros("claude-opus-5-5", { input_tokens: 0, output_tokens: 0, cache_read_input_tokens: 1000 })).toBe(400);
    expect(costMicros("some-future-model", { input_tokens: 1000, output_tokens: 0 })).toBe(10000);
  });
});

describe("Aevora AI", () => {
  it("routes tiers to real models with the server key, and strips what isn't allowed", async () => {
    const { token } = await makeUser("Dana", "member");
    seen = [];
    const r = await ask(token, { model: "aevora-fast", max_tokens: 999999, container: "x", speed: "fast" });
    expect(r.status).toBe(200);
    expect(seen[0]!.key).toBe("sk-ant-server-key");
    expect(seen[0]!.body).toMatchObject({ model: "claude-haiku-5-5", max_tokens: 16000 });
    expect(seen[0]!.body).not.toHaveProperty("container");
    expect(seen[0]!.body).not.toHaveProperty("speed");
    expect(seen[0]!.body).not.toHaveProperty("fallbacks");

    await ask(token, { model: "aevora-smart" });
    expect(seen[1]!.body).toMatchObject({ model: "claude-opus-5-5", fallbacks: "default" });
    expect(seen[1]!.beta).toBe("server-side-fallback-2026-07-01");
  });

  it("refuses anonymous use, streaming and paid server tools", async () => {
    const { token } = await makeUser("Eli", "member");
    expect((await ask("aev_nope", {})).status).toBe(401);
    expect((await ask(token, { stream: true })).status).toBe(400);
    expect((await ask(token, { tools: [{ type: "web_search_20260209", name: "web_search" }] })).status).toBe(400);
    expect((await ask(token, { tools: [{ name: "open_app", input_schema: { type: "object" } }] })).status).toBe(200);
  });

  it("enforces the daily allowance per person", async () => {
    const { token } = await makeUser("Noa", "member");
    const statuses: number[] = [];
    for (let i = 0; i < 4; i++) statuses.push((await ask(token, { model: "aevora-fast" })).status);
    // 350 micro-dollars per call, limit 1000: the 4th call is refused.
    expect(statuses).toEqual([200, 200, 200, 429]);
    const st = await (await api("/api/aevora-ai/status", { token })).json() as any;
    expect(st.usage).toEqual({ todayUsd: 0.00105, dailyLimitUsd: 0.001 });
    expect(st.server).toBeUndefined();
  });

  it("shows the owner server-wide spend", async () => {
    const owner = await makeUser("Tal", "owner");
    const st = await (await api("/api/aevora-ai/status", { token: owner.token })).json() as any;
    expect(st.enabled).toBe(true);
    expect(st.server.monthlyLimitUsd).toBe(1);
    expect(st.server.monthUsd).toBeGreaterThan(0);
    expect(st.server.people.some((p: { name: string }) => p.name === "Noa")).toBe(true);
  });
});

describe("invite-only sign-up", () => {
  it("requires an owner's invite once the server has users", async () => {
    const owner = await makeUser("Owner", "owner");
    const member = await makeUser("Member", "member");
    expect((await (await api("/api/id/config")).json() as any).inviteRequired).toBe(true);

    const noInvite = await api("/api/id/register/options", { method: "POST", body: JSON.stringify({ name: "Stranger" }) });
    expect(noInvite.status).toBe(403);
    const badInvite = await api("/api/id/register/options", { method: "POST", body: JSON.stringify({ name: "Stranger", invite: "AAAA-BBBB" }) });
    expect(badInvite.status).toBe(403);

    expect((await api("/api/id/invites", { method: "POST", token: member.token })).status).toBe(403);
    const { code } = await (await api("/api/id/invites", { method: "POST", token: owner.token })).json() as any;
    expect(code).toMatch(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/);
    const ok = await api("/api/id/register/options", { method: "POST", body: JSON.stringify({ name: "Friend", invite: code.toLowerCase() }) });
    expect(ok.status).toBe(200);

    const list = await (await api("/api/id/invites", { token: owner.token })).json() as any;
    expect(list.invites.length).toBeGreaterThan(0);
    const me = await (await api("/api/id/me", { token: owner.token })).json() as any;
    expect(me.user.role).toBe("owner");
  });
});
