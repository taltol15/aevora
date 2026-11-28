/**
 * Aevora Store. Developers publish app packages; everyone can browse and
 * install them. Every published version is signed with the Store's Ed25519
 * key, so the OS can check a package wasn't changed after publishing,
 * wherever it was copied or synced to.
 */
import { createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify, type KeyObject } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { Hono } from "hono";
import {
  CATEGORIES, compareVersions, packageDigest, validatePackage, type AppManifest, type AppPackage,
} from "@aevora/sdk";
import { packDirectory } from "@aevora/sdk/pack";
import type { CloudConfig } from "./config.js";
import { bytes, type Db } from "./db.js";
import { decryptSecret, encryptSecret } from "./vault.js";
import { requireUser, type AppEnv } from "./sessions.js";
import { RateLimiter, clientIp } from "./ratelimit.js";

export const STORE_MIGRATIONS = [
  `CREATE TABLE IF NOT EXISTS store_apps (
     id              TEXT PRIMARY KEY,
     owner_id        TEXT REFERENCES users(id) ON DELETE SET NULL,
     name            TEXT NOT NULL,
     icon            TEXT NOT NULL,
     description     TEXT NOT NULL,
     category        TEXT NOT NULL,
     author          TEXT NOT NULL,
     latest_version  TEXT NOT NULL,
     installs        INTEGER NOT NULL DEFAULT 0,
     created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
     updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
   )`,
  `CREATE TABLE IF NOT EXISTS store_versions (
     app_id      TEXT NOT NULL REFERENCES store_apps(id) ON DELETE CASCADE,
     version     TEXT NOT NULL,
     manifest    TEXT NOT NULL,
     html        TEXT NOT NULL,
     digest      TEXT NOT NULL,
     signature   TEXT NOT NULL,
     created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
     PRIMARY KEY (app_id, version)
   )`,
];

export interface StoreKeys {
  privateKey: KeyObject;
  publicKeyRaw: string;
}

const STORE_KEY_SECRET = "store-signing-key";

function keysFrom(privateKey: KeyObject): StoreKeys {
  const spki = createPublicKey(privateKey).export({ format: "der", type: "spki" });
  return { privateKey, publicKeyRaw: spki.subarray(spki.length - 32).toString("base64") };
}

const fromPkcs8 = (b64: string) => createPrivateKey({ key: Buffer.from(b64.trim(), "base64"), format: "der", type: "pkcs8" });

/**
 * The Store signing key must never change: every device pins it. Order:
 *  1. AEVORA_STORE_KEY, if set;
 *  2. the key stored in the database (encrypted with the vault key), so it
 *     survives redeploys on hosts with throwaway disks such as Railway;
 *  3. otherwise a new key, saved to the database. A key from an older
 *     store.key file is moved into the database first.
 */
export async function loadStoreKeys(db: Db, config: Pick<CloudConfig, "storeKey" | "dataDir" | "vaultKey">): Promise<StoreKeys> {
  if (config.storeKey) return keysFrom(fromPkcs8(config.storeKey));
  const aad = `aevora-server:${STORE_KEY_SECRET}`;
  const read = async () => {
    const row = (await db.query<{ iv: Uint8Array; ciphertext: Uint8Array }>(
      "SELECT iv, ciphertext FROM server_secrets WHERE name = $1",
      [STORE_KEY_SECRET],
    ))[0];
    return row ? decryptSecret(config.vaultKey, bytes(row.iv), bytes(row.ciphertext), aad) : null;
  };
  let stored: string | null;
  try {
    stored = await read();
  } catch {
    throw new Error("Can't decrypt the Store signing key. AEVORA_VAULT_KEY must be the same key this database was set up with.");
  }
  if (stored) return keysFrom(fromPkcs8(stored));

  const legacy = join(config.dataDir, "store.key");
  const pkcs8 =
    !config.dataDir.startsWith("memory://") && existsSync(legacy)
      ? readFileSync(legacy, "utf8").trim()
      : generateKeyPairSync("ed25519").privateKey.export({ format: "der", type: "pkcs8" }).toString("base64");
  const { iv, ciphertext } = encryptSecret(config.vaultKey, pkcs8, aad);
  // Two instances starting at once: the first insert wins, everyone reads it back.
  await db.query("INSERT INTO server_secrets (name, iv, ciphertext) VALUES ($1, $2, $3) ON CONFLICT (name) DO NOTHING", [
    STORE_KEY_SECRET, iv, ciphertext,
  ]);
  return keysFrom(fromPkcs8((await read())!));
}

interface VersionRow {
  app_id: string;
  version: string;
  manifest: string;
  html: string;
  digest: string;
  signature: string;
}

interface AppRow {
  id: string;
  owner_id: string | null;
  name: string;
  icon: string;
  description: string;
  category: string;
  author: string;
  latest_version: string;
  installs: number;
  created_at: Date;
  updated_at: Date;
}

const summary = (a: AppRow, permissions: string[] = []) => ({
  id: a.id,
  name: a.name,
  icon: a.icon,
  description: a.description,
  category: a.category,
  author: a.author,
  version: a.latest_version,
  installs: a.installs,
  official: a.owner_id === null,
  updatedAt: a.updated_at,
  permissions,
});

export class StoreService {
  constructor(private db: Db, private keys: StoreKeys) {}

  async migrate() {
    for (const m of STORE_MIGRATIONS) await this.db.query(m);
  }

  /**
   * Make sure every stored version is signed by the current key. Versions
   * signed by a previous key (e.g. after a key was lost) are re-signed, so the
   * Store keeps working; devices that pinned the old key are told to re-trust.
   */
  async ensureSignatures(): Promise<number> {
    const publicKey = createPublicKey(this.keys.privateKey);
    const rows = await this.db.query<VersionRow>("SELECT * FROM store_versions");
    let resigned = 0;
    for (const row of rows) {
      const pkg: AppPackage = { format: "aevora-app@1", manifest: JSON.parse(row.manifest) as AppManifest, html: row.html };
      const digest = await packageDigest(pkg);
      const ok = digest === row.digest && verify(null, Buffer.from(digest), publicKey, Buffer.from(row.signature, "base64"));
      if (ok) continue;
      const signature = sign(null, Buffer.from(digest), this.keys.privateKey).toString("base64");
      await this.db.query("UPDATE store_versions SET digest = $3, signature = $4 WHERE app_id = $1 AND version = $2", [
        row.app_id, row.version, digest, signature,
      ]);
      resigned++;
    }
    if (resigned) console.warn(`[aevora] re-signed ${resigned} Store package version(s) with the current Store key`);
    return resigned;
  }

  /** Publish a version. `ownerId` null means an official Aevora app (seeded). */
  async publish(pkg: AppPackage, ownerId: string | null): Promise<{ ok: true } | { ok: false; status: 400 | 403 | 409; error: string }> {
    const m = pkg.manifest;
    const existing = (await this.db.query<AppRow>("SELECT * FROM store_apps WHERE id = $1", [m.id]))[0];
    if (existing && existing.owner_id !== ownerId) {
      return { ok: false, status: 403, error: `The id "${m.id}" belongs to another developer. Choose your own id.` };
    }
    if (existing && compareVersions(m.version, existing.latest_version) <= 0) {
      return { ok: false, status: 409, error: `Version ${m.version} isn't newer than the published ${existing.latest_version}. Bump "version" in manifest.json.` };
    }
    const digest = await packageDigest(pkg);
    const signature = sign(null, Buffer.from(digest), this.keys.privateKey).toString("base64");
    if (existing) {
      await this.db.query(
        `UPDATE store_apps SET name=$2, icon=$3, description=$4, category=$5, author=$6, latest_version=$7, updated_at=now() WHERE id=$1`,
        [m.id, m.name, m.icon, m.description, m.category, m.author, m.version],
      );
    } else {
      await this.db.query(
        `INSERT INTO store_apps (id, owner_id, name, icon, description, category, author, latest_version) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)`,
        [m.id, ownerId, m.name, m.icon, m.description, m.category, m.author, m.version],
      );
    }
    await this.db.query(
      "INSERT INTO store_versions (app_id, version, manifest, html, digest, signature) VALUES ($1,$2,$3,$4,$5,$6)",
      [m.id, m.version, JSON.stringify(m), pkg.html, digest, signature],
    );
    return { ok: true };
  }

  async getPackage(id: string, version?: string) {
    const rows = await this.db.query<VersionRow>(
      version
        ? "SELECT * FROM store_versions WHERE app_id = $1 AND version = $2"
        : "SELECT v.* FROM store_versions v JOIN store_apps a ON a.id = v.app_id AND a.latest_version = v.version WHERE a.id = $1",
      version ? [id, version] : [id],
    );
    const row = rows[0];
    if (!row) return null;
    const pkg: AppPackage = { format: "aevora-app@1", manifest: JSON.parse(row.manifest) as AppManifest, html: row.html };
    return { package: pkg, digest: row.digest, signature: row.signature };
  }

  async latestPermissions(ids: string[]): Promise<Map<string, string[]>> {
    if (!ids.length) return new Map();
    const rows = await this.db.query<{ app_id: string; manifest: string }>(
      `SELECT v.app_id, v.manifest FROM store_versions v JOIN store_apps a ON a.id = v.app_id AND a.latest_version = v.version
       WHERE v.app_id = ANY($1)`,
      [ids],
    );
    return new Map(rows.map((r) => [r.app_id, (JSON.parse(r.manifest) as AppManifest).permissions]));
  }

  /** Publish every example app in `dir` that is new or newer than the Store's copy. */
  async seed(dir: string) {
    if (!existsSync(dir)) return 0;
    let published = 0;
    for (const name of readdirSync(dir)) {
      const appDir = join(dir, name);
      if (!existsSync(join(appDir, "manifest.json"))) continue;
      try {
        const pkg = await packDirectory(appDir);
        const r = await this.publish(pkg, null);
        if (r.ok) published++;
      } catch (err) {
        console.warn(`[aevora] couldn't seed ${name}:`, (err as Error).message);
      }
    }
    return published;
  }
}

export function storeRoutes(db: Db, config: CloudConfig, store: StoreService, keys: StoreKeys) {
  const app = new Hono<AppEnv>();
  const auth = requireUser(db);
  const limiter = new RateLimiter();

  app.get("/key", (c) => c.json({ algorithm: "Ed25519", publicKey: keys.publicKeyRaw }));

  app.get("/apps", async (c) => {
    const q = (c.req.query("q") ?? "").trim().slice(0, 60).toLowerCase();
    const category = c.req.query("category");
    const where: string[] = [];
    const params: unknown[] = [];
    if (q) {
      params.push(`%${q.replace(/[%_\\]/g, "\\$&")}%`);
      where.push(`(lower(name) LIKE $${params.length} OR lower(description) LIKE $${params.length} OR lower(author) LIKE $${params.length})`);
    }
    if (category && (CATEGORIES as readonly string[]).includes(category)) {
      params.push(category);
      where.push(`category = $${params.length}`);
    }
    const rows = await db.query<AppRow>(
      `SELECT * FROM store_apps ${where.length ? "WHERE " + where.join(" AND ") : ""} ORDER BY (owner_id IS NULL) DESC, installs DESC, name LIMIT 100`,
      params,
    );
    const perms = await store.latestPermissions(rows.map((r) => r.id));
    return c.json({ apps: rows.map((r) => summary(r, perms.get(r.id))), categories: CATEGORIES });
  });

  app.get("/apps/:id", async (c) => {
    const row = (await db.query<AppRow>("SELECT * FROM store_apps WHERE id = $1", [c.req.param("id")]))[0];
    if (!row) return c.json({ error: "No such app" }, 404);
    const versions = await db.query<{ version: string; created_at: Date }>(
      "SELECT version, created_at FROM store_versions WHERE app_id = $1 ORDER BY created_at DESC",
      [row.id],
    );
    const perms = await store.latestPermissions([row.id]);
    return c.json({ app: summary(row, perms.get(row.id)), versions: versions.map((v) => ({ version: v.version, publishedAt: v.created_at })) });
  });

  app.get("/apps/:id/package", async (c) => {
    const r = await store.getPackage(c.req.param("id"), c.req.query("version") || undefined);
    return r ? c.json(r) : c.json({ error: "No such app or version" }, 404);
  });

  app.post("/apps/:id/installed", auth, async (c) => {
    if (!limiter.hit(`install:${c.get("user").userId}:${c.req.param("id")}`, 1, 24 * 3600_000)) return c.json({ ok: true });
    await db.query("UPDATE store_apps SET installs = installs + 1 WHERE id = $1", [c.req.param("id")]);
    return c.json({ ok: true });
  });

  app.post("/apps", auth, async (c) => {
    if (!limiter.hit(`publish:${clientIp(c, config.trustProxy)}`, 20, 3600_000)) {
      return c.json({ error: "Too many uploads. Try again later." }, 429);
    }
    const body = await c.req.json().catch(() => null);
    const result = validatePackage(body);
    if (!result.ok) return c.json({ error: "The package has problems", details: result.errors }, 400);
    const r = await store.publish(result.pkg, c.get("user").userId);
    if (!r.ok) return c.json({ error: r.error }, r.status);
    return c.json({ ok: true, id: result.pkg.manifest.id, version: result.pkg.manifest.version });
  });

  app.get("/mine", auth, async (c) => {
    const rows = await db.query<AppRow>("SELECT * FROM store_apps WHERE owner_id = $1 ORDER BY updated_at DESC", [c.get("user").userId]);
    return c.json({ apps: rows.map((r) => summary(r)) });
  });

  app.delete("/apps/:id", auth, async (c) => {
    const rows = await db.query("DELETE FROM store_apps WHERE id = $1 AND owner_id = $2 RETURNING id", [c.req.param("id"), c.get("user").userId]);
    return rows.length ? c.json({ ok: true }) : c.json({ error: "You can only unpublish your own apps" }, 403);
  });

  return app;
}
