/**
 * Aevora ID key vault + AI relay.
 *
 * Users store provider API keys here once; they're encrypted at rest with
 * AES-256-GCM and never sent back to any browser. AI requests from Aevora go
 * to /api/ai/<provider>/…, authenticated with the Aevora session, and the
 * relay swaps in the real key on the way to the provider. This also removes
 * the need for browser-direct provider access (and its CORS limits).
 */
import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { Hono } from "hono";
import type { CloudConfig } from "./config.js";
import { bytes, type Db } from "./db.js";
import { requireUser, resolveSession, type AppEnv } from "./sessions.js";

export const VAULT_PROVIDERS = ["anthropic", "openai"] as const;
type VaultProvider = (typeof VAULT_PROVIDERS)[number];
const isProvider = (p: string): p is VaultProvider => (VAULT_PROVIDERS as readonly string[]).includes(p);

export function encryptSecret(key: Buffer, plaintext: string, aad: string) {
  const iv = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", key, iv);
  cipher.setAAD(Buffer.from(aad));
  const ct = Buffer.concat([cipher.update(plaintext, "utf8"), cipher.final(), cipher.getAuthTag()]);
  return { iv, ciphertext: ct };
}

export function decryptSecret(key: Buffer, iv: Uint8Array, ciphertext: Uint8Array, aad: string): string {
  const data = Buffer.from(ciphertext);
  const tag = data.subarray(data.length - 16);
  const body = data.subarray(0, data.length - 16);
  const decipher = createDecipheriv("aes-256-gcm", key, Buffer.from(iv));
  decipher.setAAD(Buffer.from(aad));
  decipher.setAuthTag(tag);
  return Buffer.concat([decipher.update(body), decipher.final()]).toString("utf8");
}

/** The AAD binds each ciphertext to its owner and provider, so rows can't be swapped. */
const aadFor = (userId: string, provider: string) => `aevora-vault:${userId}:${provider}`;

async function readKey(db: Db, config: CloudConfig, userId: string, provider: VaultProvider) {
  const rows = await db.query<{ iv: Uint8Array; ciphertext: Uint8Array }>(
    "SELECT iv, ciphertext FROM vault WHERE user_id = $1 AND provider = $2",
    [userId, provider],
  );
  const row = rows[0];
  return row ? decryptSecret(config.vaultKey, bytes(row.iv), bytes(row.ciphertext), aadFor(userId, provider)) : null;
}

export function vaultRoutes(db: Db, config: CloudConfig) {
  const app = new Hono<AppEnv>();
  app.use("*", requireUser(db));

  app.get("/", async (c) => {
    const rows = await db.query<{ provider: string; hint: string; updated_at: Date }>(
      "SELECT provider, hint, updated_at FROM vault WHERE user_id = $1 ORDER BY provider",
      [c.get("user").userId],
    );
    return c.json({ keys: rows.map((r) => ({ provider: r.provider, hint: r.hint, updatedAt: r.updated_at })) });
  });

  app.put("/:provider", async (c) => {
    const provider = c.req.param("provider");
    if (!isProvider(provider)) return c.json({ error: "Unknown provider" }, 400);
    const body = await c.req.json().catch(() => ({}));
    const apiKey = typeof body.apiKey === "string" ? body.apiKey.trim() : "";
    if (apiKey.length < 8 || apiKey.length > 500) return c.json({ error: "That doesn't look like an API key" }, 400);
    const userId = c.get("user").userId;
    const { iv, ciphertext } = encryptSecret(config.vaultKey, apiKey, aadFor(userId, provider));
    const hint = `…${apiKey.slice(-4)}`;
    await db.query(
      `INSERT INTO vault (user_id, provider, iv, ciphertext, hint) VALUES ($1, $2, $3, $4, $5)
       ON CONFLICT (user_id, provider) DO UPDATE SET iv = $3, ciphertext = $4, hint = $5, updated_at = now()`,
      [userId, provider, iv, ciphertext, hint],
    );
    return c.json({ ok: true, hint });
  });

  app.delete("/:provider", async (c) => {
    await db.query("DELETE FROM vault WHERE user_id = $1 AND provider = $2", [c.get("user").userId, c.req.param("provider")]);
    return c.json({ ok: true });
  });

  return app;
}

/** Headers we forward to providers. Everything else (cookies, our auth) stays here. */
const FORWARD = ["content-type", "accept", "anthropic-version", "anthropic-beta", "openai-organization"];

export function relayRoutes(db: Db, config: CloudConfig) {
  const app = new Hono();

  app.all("/:provider/*", async (c) => {
    const provider = c.req.param("provider");
    if (!isProvider(provider)) return c.json({ error: "Unknown provider" }, 404);

    // The browser SDKs send our session token where they'd normally send the
    // provider key: as x-api-key or as a bearer token, depending on the SDK.
    const token = [c.req.header("x-api-key"), c.req.header("authorization")?.replace(/^Bearer\s+/i, "")].find((t) =>
      t?.startsWith("aev_"),
    );
    const user = await resolveSession(db, token);
    if (!user) return c.json({ error: { type: "authentication_error", message: "Sign in to Aevora to use the vault." } }, 401);

    const apiKey = await readKey(db, config, user.userId, provider);
    if (!apiKey) return c.json({ error: { type: "authentication_error", message: `No ${provider} key in your Aevora vault.` } }, 401);

    const rest = c.req.path.replace(new RegExp(`^.*?/ai/${provider}`), "");
    const target = `${config.upstream[provider].replace(/\/+$/, "")}${rest}${new URL(c.req.url).search}`;
    const headers = new Headers();
    for (const h of FORWARD) {
      const v = c.req.header(h);
      if (v) headers.set(h, v);
    }
    if (provider === "anthropic") headers.set("x-api-key", apiKey);
    else headers.set("authorization", `Bearer ${apiKey}`);

    const upstream = await fetch(target, {
      method: c.req.method,
      headers,
      body: ["GET", "HEAD"].includes(c.req.method) ? undefined : await c.req.arrayBuffer(),
    }).catch(() => null);
    if (!upstream) return c.json({ error: { type: "api_error", message: `Can't reach ${provider}.` } }, 502);

    const out = new Headers();
    for (const h of ["content-type", "request-id", "retry-after", "x-should-retry"]) {
      const v = upstream.headers.get(h);
      if (v) out.set(h, v);
    }
    return new Response(upstream.body, { status: upstream.status, headers: out });
  });

  return app;
}
