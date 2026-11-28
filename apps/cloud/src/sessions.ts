import { createHash, randomBytes, randomUUID } from "node:crypto";
import type { Context, Next } from "hono";
import type { Db } from "./db.js";

export type Role = "owner" | "member";

export interface SessionUser {
  userId: string;
  sessionId: string;
  name: string;
  role: Role;
}

/** Session tokens are random 256-bit values; only their SHA-256 is stored. */
export const hashToken = (token: string) => createHash("sha256").update(token).digest("hex");

export async function createSession(db: Db, userId: string, device: string): Promise<string> {
  const token = "aev_" + randomBytes(32).toString("base64url");
  await db.query("INSERT INTO sessions (id, token_hash, user_id, device) VALUES ($1, $2, $3, $4)", [
    randomUUID(),
    hashToken(token),
    userId,
    device.slice(0, 80) || "Unknown device",
  ]);
  return token;
}

export async function resolveSession(db: Db, token: string | undefined | null): Promise<SessionUser | null> {
  if (!token || !token.startsWith("aev_")) return null;
  const rows = await db.query<{ id: string; user_id: string; name: string; role: string }>(
    `UPDATE sessions s SET last_seen = now() FROM users u
     WHERE s.token_hash = $1 AND u.id = s.user_id
     RETURNING s.id, s.user_id, u.name, u.role`,
    [hashToken(token)],
  );
  const row = rows[0];
  return row ? { userId: row.user_id, sessionId: row.id, name: row.name, role: row.role === "owner" ? "owner" : "member" } : null;
}

export function bearer(c: Context): string | null {
  const h = c.req.header("authorization");
  return h?.startsWith("Bearer ") ? h.slice(7).trim() : null;
}

export type AppEnv = { Variables: { user: SessionUser } };

/** Hono middleware: require a valid session, expose it as c.get("user"). */
export const requireUser = (db: Db) => async (c: Context<AppEnv>, next: Next) => {
  const user = await resolveSession(db, bearer(c));
  if (!user) return c.json({ error: "Sign in required" }, 401);
  c.set("user", user);
  await next();
};
