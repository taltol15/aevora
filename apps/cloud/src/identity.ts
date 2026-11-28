/**
 * Aevora ID: accounts without passwords.
 *  - Passkeys (WebAuthn) to create an account and sign in
 *  - Device linking: a signed-in device shows a one-time code, a new device
 *    enters it. Works where passkeys can't (e.g. plain http on a home network).
 *  - Device list with remote sign-out
 */
import { randomBytes, randomUUID } from "node:crypto";
import { Hono, type Context } from "hono";
import {
  generateAuthenticationOptions,
  generateRegistrationOptions,
  verifyAuthenticationResponse,
  verifyRegistrationResponse,
  type AuthenticationResponseJSON,
  type RegistrationResponseJSON,
} from "@simplewebauthn/server";
import type { CloudConfig } from "./config.js";
import { bytes, type Db } from "./db.js";
import { bearer, createSession, hashToken, requireUser, type AppEnv } from "./sessions.js";
import { RateLimiter, clientIp } from "./ratelimit.js";

interface Flow {
  kind: "register" | "add-passkey" | "login";
  inviteHash?: string;
  challenge: string;
  origin: string;
  rpID: string;
  userId?: string;
  name?: string;
  expires: number;
}

interface LinkCode {
  userId: string;
  expires: number;
}

const FLOW_TTL = 5 * 60_000;
const INVITE_TTL_DAYS = 7;
const LINK_TTL = 5 * 60_000;
const CODE_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"; // no 0/O, 1/I

export function identityRoutes(db: Db, config: CloudConfig) {
  const app = new Hono<AppEnv>();
  const flows = new Map<string, Flow>();
  const linkCodes = new Map<string, LinkCode>();
  const limiter = new RateLimiter();
  const auth = requireUser(db);

  const sweep = () => {
    const now = Date.now();
    for (const [k, f] of flows) if (f.expires < now) flows.delete(k);
    for (const [k, l] of linkCodes) if (l.expires < now) linkCodes.delete(k);
  };

  /** The passkey origin must be one we serve; the RP ID is its hostname. */
  const originOf = (c: Context) => {
    const origin = (c.req.header("origin") ?? "").replace(/\/+$/, "");
    if (!config.origins.includes(origin)) return null;
    return { origin, rpID: new URL(origin).hostname };
  };

  const startFlow = (flow: Omit<Flow, "expires">) => {
    sweep();
    const flowId = randomUUID();
    flows.set(flowId, { ...flow, expires: Date.now() + FLOW_TTL });
    return flowId;
  };

  const takeFlow = (flowId: unknown, kind: Flow["kind"]) => {
    if (typeof flowId !== "string") return null;
    const flow = flows.get(flowId);
    flows.delete(flowId); // single use
    return flow && flow.kind === kind && flow.expires > Date.now() ? flow : null;
  };

  const inviteRequired = async () =>
    config.registration === "invite" && (await db.query("SELECT 1 FROM users LIMIT 1")).length > 0;

  const limited = (c: Context, bucket: string, max: number) =>
    !limiter.hit(`${bucket}:${clientIp(c, config.trustProxy)}`, max, 60_000);

  // ── Create an account with a passkey ───────────────────────────────
  app.post("/register/options", async (c) => {
    if (limited(c, "register", 20)) return c.json({ error: "Too many attempts. Wait a minute." }, 429);
    const o = originOf(c);
    if (!o) return c.json({ error: "Origin not allowed" }, 403);
    const body = await c.req.json().catch(() => ({}));
    const name = typeof body.name === "string" ? body.name.trim().slice(0, 60) : "";
    if (!name) return c.json({ error: "Choose a name" }, 400);
    let inviteHash: string | undefined;
    if (await inviteRequired()) {
      if (typeof body.invite !== "string" || !body.invite.trim()) {
        return c.json({ error: "This Aevora is invite-only. Ask its owner for an invite code." }, 403);
      }
      inviteHash = hashToken(normalizeCode(body.invite));
      const ok = await db.query(
        "SELECT 1 FROM invites WHERE code_hash = $1 AND used_by IS NULL AND expires_at > now()",
        [inviteHash],
      );
      if (!ok.length) return c.json({ error: "That invite code is wrong, used or expired." }, 403);
    }
    const userId = randomUUID();
    const options = await generateRegistrationOptions({
      rpName: config.rpName,
      rpID: o.rpID,
      userName: name,
      userDisplayName: name,
      userID: new TextEncoder().encode(userId),
      attestationType: "none",
      authenticatorSelection: { residentKey: "required", userVerification: "preferred" },
    });
    const flowId = startFlow({ kind: "register", challenge: options.challenge, ...o, userId, name, inviteHash });
    return c.json({ flowId, options });
  });

  app.post("/register/verify", async (c) => {
    const body = await c.req.json().catch(() => ({}));
    const flow = takeFlow(body.flowId, "register");
    if (!flow?.userId || !flow.name) return c.json({ error: "This sign-up expired. Start again." }, 400);
    const verification = await verifyRegistrationResponse({
      response: body.response as RegistrationResponseJSON,
      expectedChallenge: flow.challenge,
      expectedOrigin: flow.origin,
      expectedRPID: flow.rpID,
      requireUserVerification: false,
    }).catch(() => null);
    if (!verification?.verified) return c.json({ error: "The passkey couldn't be verified." }, 400);
    const cred = verification.registrationInfo.credential;
    // The first account on a server becomes its owner.
    const isFirst = !(await db.query("SELECT 1 FROM users LIMIT 1")).length;
    if (!isFirst && (await inviteRequired()) && !flow.inviteHash) {
      return c.json({ error: "This Aevora is invite-only." }, 403);
    }
    await db.query("INSERT INTO users (id, name, role) VALUES ($1, $2, $3)", [flow.userId, flow.name, isFirst ? "owner" : "member"]);
    if (flow.inviteHash) {
      const used = await db.query(
        "UPDATE invites SET used_by = $2, used_at = now() WHERE code_hash = $1 AND used_by IS NULL AND expires_at > now() RETURNING code_hash",
        [flow.inviteHash, flow.userId],
      );
      if (!used.length) {
        await db.query("DELETE FROM users WHERE id = $1", [flow.userId]);
        return c.json({ error: "That invite code was just used or expired." }, 403);
      }
    }
    await db.query(
      "INSERT INTO credentials (id, user_id, public_key, counter, transports, label) VALUES ($1, $2, $3, $4, $5, $6)",
      [cred.id, flow.userId, cred.publicKey, cred.counter, cred.transports ?? [], deviceName(body.device)],
    );
    const token = await createSession(db, flow.userId, deviceName(body.device));
    return c.json({ token, user: { id: flow.userId, name: flow.name, role: isFirst ? "owner" : "member" } });
  });

  // ── Server sign-up rules (public) ──────────────────────────────────
  app.get("/config", async (c) => c.json({ inviteRequired: await inviteRequired() }));

  // ── Invites (owner only) ───────────────────────────────────────────
  app.post("/invites", auth, async (c) => {
    if (c.get("user").role !== "owner") return c.json({ error: "Only the owner can invite people." }, 403);
    const raw = Array.from(randomBytes(8), (b) => CODE_ALPHABET[b % CODE_ALPHABET.length]).join("");
    const code = `${raw.slice(0, 4)}-${raw.slice(4)}`;
    const expires = new Date(Date.now() + INVITE_TTL_DAYS * 86400_000);
    await db.query("INSERT INTO invites (code_hash, created_by, expires_at) VALUES ($1, $2, $3)", [
      hashToken(normalizeCode(code)), c.get("user").userId, expires,
    ]);
    return c.json({ code, expiresAt: expires.toISOString() });
  });

  app.get("/invites", auth, async (c) => {
    if (c.get("user").role !== "owner") return c.json({ error: "Only the owner can see invites." }, 403);
    const rows = await db.query<{ created_at: Date; expires_at: Date; used_at: Date | null; name: string | null }>(
      `SELECT i.created_at, i.expires_at, i.used_at, u.name FROM invites i LEFT JOIN users u ON u.id = i.used_by
       ORDER BY i.created_at DESC LIMIT 50`,
    );
    return c.json({
      invites: rows.map((r) => ({ createdAt: r.created_at, expiresAt: r.expires_at, usedAt: r.used_at, usedBy: r.name })),
    });
  });

  // ── Sign in with a passkey ─────────────────────────────────────────
  app.post("/login/options", async (c) => {
    if (limited(c, "login", 30)) return c.json({ error: "Too many attempts. Wait a minute." }, 429);
    const o = originOf(c);
    if (!o) return c.json({ error: "Origin not allowed" }, 403);
    const options = await generateAuthenticationOptions({ rpID: o.rpID, userVerification: "preferred" });
    const flowId = startFlow({ kind: "login", challenge: options.challenge, ...o });
    return c.json({ flowId, options });
  });

  app.post("/login/verify", async (c) => {
    const body = await c.req.json().catch(() => ({}));
    const flow = takeFlow(body.flowId, "login");
    if (!flow) return c.json({ error: "This sign-in expired. Try again." }, 400);
    const response = body.response as AuthenticationResponseJSON;
    const rows = await db.query<{ id: string; user_id: string; public_key: Uint8Array; counter: string | number; transports: string[]; name: string; role: string }>(
      "SELECT c.*, u.name, u.role FROM credentials c JOIN users u ON u.id = c.user_id WHERE c.id = $1",
      [response?.id],
    );
    const row = rows[0];
    if (!row) return c.json({ error: "This passkey isn't registered with Aevora." }, 400);
    const verification = await verifyAuthenticationResponse({
      response,
      expectedChallenge: flow.challenge,
      expectedOrigin: flow.origin,
      expectedRPID: flow.rpID,
      credential: { id: row.id, publicKey: bytes(row.public_key), counter: Number(row.counter), transports: row.transports },
      requireUserVerification: false,
    }).catch(() => null);
    if (!verification?.verified) return c.json({ error: "The passkey couldn't be verified." }, 400);
    await db.query("UPDATE credentials SET counter = $1, last_used = now() WHERE id = $2", [
      verification.authenticationInfo.newCounter,
      row.id,
    ]);
    const token = await createSession(db, row.user_id, deviceName(body.device));
    return c.json({ token, user: { id: row.user_id, name: row.name, role: row.role } });
  });

  // ── Add another passkey to a signed-in account ─────────────────────
  app.post("/passkeys/options", auth, async (c) => {
    const o = originOf(c);
    if (!o) return c.json({ error: "Origin not allowed" }, 403);
    const user = c.get("user");
    const existing = await db.query<{ id: string; transports: string[] }>(
      "SELECT id, transports FROM credentials WHERE user_id = $1",
      [user.userId],
    );
    const options = await generateRegistrationOptions({
      rpName: config.rpName,
      rpID: o.rpID,
      userName: user.name,
      userID: new TextEncoder().encode(user.userId),
      attestationType: "none",
      excludeCredentials: existing.map((e) => ({ id: e.id, transports: e.transports })),
      authenticatorSelection: { residentKey: "required", userVerification: "preferred" },
    });
    const flowId = startFlow({ kind: "add-passkey", challenge: options.challenge, ...o, userId: user.userId });
    return c.json({ flowId, options });
  });

  app.post("/passkeys/verify", auth, async (c) => {
    const body = await c.req.json().catch(() => ({}));
    const flow = takeFlow(body.flowId, "add-passkey");
    if (!flow || flow.userId !== c.get("user").userId) return c.json({ error: "This request expired. Try again." }, 400);
    const verification = await verifyRegistrationResponse({
      response: body.response as RegistrationResponseJSON,
      expectedChallenge: flow.challenge,
      expectedOrigin: flow.origin,
      expectedRPID: flow.rpID,
      requireUserVerification: false,
    }).catch(() => null);
    if (!verification?.verified) return c.json({ error: "The passkey couldn't be verified." }, 400);
    const cred = verification.registrationInfo.credential;
    await db.query(
      "INSERT INTO credentials (id, user_id, public_key, counter, transports, label) VALUES ($1, $2, $3, $4, $5, $6)",
      [cred.id, flow.userId, cred.publicKey, cred.counter, cred.transports ?? [], deviceName(body.device)],
    );
    return c.json({ ok: true });
  });

  // ── Link a new device with a one-time code ─────────────────────────
  app.post("/link", auth, (c) => {
    sweep();
    const raw = Array.from(randomBytes(8), (b) => CODE_ALPHABET[b % CODE_ALPHABET.length]).join("");
    const code = `${raw.slice(0, 4)}-${raw.slice(4)}`;
    const expires = Date.now() + LINK_TTL;
    linkCodes.set(hashToken(normalizeCode(code)), { userId: c.get("user").userId, expires });
    return c.json({ code, expiresAt: new Date(expires).toISOString() });
  });

  app.post("/link/claim", async (c) => {
    if (limited(c, "claim", 10)) return c.json({ error: "Too many attempts. Wait a minute." }, 429);
    const body = await c.req.json().catch(() => ({}));
    const key = hashToken(normalizeCode(String(body.code ?? "")));
    const link = linkCodes.get(key);
    linkCodes.delete(key); // single use, even on failure paths below
    if (!link || link.expires < Date.now()) return c.json({ error: "That code is wrong or expired." }, 400);
    const users = await db.query<{ name: string; role: string }>("SELECT name, role FROM users WHERE id = $1", [link.userId]);
    if (!users[0]) return c.json({ error: "That account no longer exists." }, 400);
    const token = await createSession(db, link.userId, deviceName(body.device));
    return c.json({ token, user: { id: link.userId, name: users[0].name, role: users[0].role } });
  });

  // ── Account, devices, sign-out ─────────────────────────────────────
  app.get("/me", auth, async (c) => {
    const user = c.get("user");
    const devices = await db.query<{ id: string; device: string; created_at: Date; last_seen: Date }>(
      "SELECT id, device, created_at, last_seen FROM sessions WHERE user_id = $1 ORDER BY last_seen DESC",
      [user.userId],
    );
    const passkeys = await db.query<{ label: string; created_at: Date; last_used: Date | null }>(
      "SELECT label, created_at, last_used FROM credentials WHERE user_id = $1 ORDER BY created_at",
      [user.userId],
    );
    return c.json({
      user: { id: user.userId, name: user.name, role: user.role },
      devices: devices.map((d) => ({
        id: d.id, device: d.device, createdAt: d.created_at, lastSeen: d.last_seen, current: d.id === user.sessionId,
      })),
      passkeys: passkeys.map((p) => ({ label: p.label, createdAt: p.created_at, lastUsed: p.last_used })),
    });
  });

  app.delete("/devices/:id", auth, async (c) => {
    const rows = await db.query("DELETE FROM sessions WHERE id = $1 AND user_id = $2 RETURNING id", [
      c.req.param("id"),
      c.get("user").userId,
    ]);
    return rows.length ? c.json({ ok: true }) : c.json({ error: "No such device" }, 404);
  });

  app.post("/logout", async (c) => {
    const token = bearer(c);
    if (token) await db.query("DELETE FROM sessions WHERE token_hash = $1", [hashToken(token)]);
    return c.json({ ok: true });
  });

  return app;
}

const normalizeCode = (code: string) => code.toUpperCase().replace(/[^A-Z0-9]/g, "");
const deviceName = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim().slice(0, 80) : "Unknown device");
