/**
 * Storage. One tiny interface over two drivers:
 *  - real PostgreSQL (`DATABASE_URL`), for production
 *  - PGlite, Postgres compiled to WASM, for development and tests
 * Both speak the same SQL, so the code never branches on the driver.
 */
import type { CloudConfig } from "./config.js";

export interface Db {
  query<T = Record<string, unknown>>(sql: string, params?: unknown[]): Promise<T[]>;
  close(): Promise<void>;
  driver: "postgres" | "pglite";
}

const MIGRATIONS: string[] = [
  `CREATE TABLE IF NOT EXISTS users (
     id          TEXT PRIMARY KEY,
     name        TEXT NOT NULL,
     created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
   )`,
  `CREATE TABLE IF NOT EXISTS credentials (
     id          TEXT PRIMARY KEY,
     user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
     public_key  BYTEA NOT NULL,
     counter     BIGINT NOT NULL DEFAULT 0,
     transports  TEXT[] NOT NULL DEFAULT '{}',
     label       TEXT NOT NULL DEFAULT '',
     created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
     last_used   TIMESTAMPTZ
   )`,
  `CREATE INDEX IF NOT EXISTS credentials_user ON credentials(user_id)`,
  `CREATE TABLE IF NOT EXISTS sessions (
     id          TEXT PRIMARY KEY,
     token_hash  TEXT NOT NULL UNIQUE,
     user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
     device      TEXT NOT NULL DEFAULT 'Unknown device',
     created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
     last_seen   TIMESTAMPTZ NOT NULL DEFAULT now()
   )`,
  `CREATE INDEX IF NOT EXISTS sessions_user ON sessions(user_id)`,
  `CREATE TABLE IF NOT EXISTS docs (
     user_id     TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
     state       BYTEA NOT NULL,
     updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
   )`,
  `CREATE TABLE IF NOT EXISTS vault (
     user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
     provider    TEXT NOT NULL,
     iv          BYTEA NOT NULL,
     ciphertext  BYTEA NOT NULL,
     hint        TEXT NOT NULL DEFAULT '',
     updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
     PRIMARY KEY (user_id, provider)
   )`,
  `CREATE TABLE IF NOT EXISTS server_secrets (
     name        TEXT PRIMARY KEY,
     iv          BYTEA NOT NULL,
     ciphertext  BYTEA NOT NULL,
     created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
   )`,
];

export async function openDb(config: Pick<CloudConfig, "databaseUrl" | "dataDir">): Promise<Db> {
  let db: Db;
  if (config.databaseUrl) {
    const { default: pg } = await import("pg");
    const pool = new pg.Pool({ connectionString: config.databaseUrl, max: 10 });
    db = {
      driver: "postgres",
      async query(sql, params = []) {
        const r = await pool.query(sql, params as unknown[]);
        return r.rows;
      },
      close: () => pool.end(),
    };
  } else {
    const { PGlite } = await import("@electric-sql/pglite");
    const lite = config.dataDir.startsWith("memory://")
      ? new PGlite()
      : new PGlite(`${config.dataDir.replace(/\/+$/, "")}/pg`);
    await lite.waitReady;
    db = {
      driver: "pglite",
      async query(sql, params = []) {
        const r = await lite.query(sql, params as unknown[]);
        return r.rows as never;
      },
      close: () => lite.close(),
    };
  }
  for (const m of MIGRATIONS) await db.query(m);
  return db;
}

/** Drivers return BYTEA as Buffer (pg) or Uint8Array (PGlite); normalize. */
export const bytes = (v: unknown): Uint8Array<ArrayBuffer> =>
  v instanceof Uint8Array ? new Uint8Array(v) : new Uint8Array();
