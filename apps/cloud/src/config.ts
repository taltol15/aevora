import { mkdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { randomBytes } from "node:crypto";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export interface CloudConfig {
  port: number;
  /** postgres:// URL. When unset, an embedded Postgres (PGlite) is used. */
  databaseUrl?: string;
  /** Where embedded data lives ("memory://" for tests). */
  dataDir: string;
  /** Browser origins allowed to use the API and passkeys, e.g. http://localhost:5173. */
  origins: string[];
  rpName: string;
  /** 32-byte key that encrypts the AI key vault. */
  vaultKey: Buffer;
  /** Built shell to serve at / (optional). */
  shellDir?: string;
  upstream: { anthropic: string; openai: string };
  /** Trust X-Forwarded-For (only behind a reverse proxy you control). */
  trustProxy: boolean;
  /** Ed25519 private key (PKCS#8 DER, base64) that signs Store packages. */
  storeKey?: string;
  /** Folder of example apps published to the Store on startup. */
  seedDir?: string;
}

function loadVaultKey(dataDir: string, fromEnv?: string): Buffer {
  if (fromEnv) {
    const key = Buffer.from(fromEnv, "base64");
    if (key.length !== 32) throw new Error("AEVORA_VAULT_KEY must be 32 bytes, base64-encoded");
    return key;
  }
  if (dataDir.startsWith("memory://")) return randomBytes(32);
  // Development convenience: generate a key once and keep it next to the data.
  const file = join(dataDir, "vault.key");
  if (existsSync(file)) return Buffer.from(readFileSync(file, "utf8").trim(), "base64");
  mkdirSync(dataDir, { recursive: true });
  const key = randomBytes(32);
  writeFileSync(file, key.toString("base64"), { mode: 0o600 });
  console.warn(`[aevora] No AEVORA_VAULT_KEY set; generated one at ${file}. Set it explicitly in production.`);
  return key;
}

export function loadConfig(env: NodeJS.ProcessEnv = process.env, overrides: Partial<CloudConfig> = {}): CloudConfig {
  const dataDir = overrides.dataDir ?? (env.AEVORA_DATA_DIR ? resolve(env.AEVORA_DATA_DIR) : resolve("data"));
  const port = Number(env.PORT ?? 8787);
  return {
    port,
    databaseUrl: env.DATABASE_URL || undefined,
    dataDir,
    origins: (env.AEVORA_ORIGINS ?? `http://localhost:5173,http://localhost:${port}`)
      .split(",")
      .map((o) => o.trim().replace(/\/+$/, ""))
      .filter(Boolean),
    rpName: env.AEVORA_RP_NAME ?? "Aevora",
    vaultKey: overrides.vaultKey ?? loadVaultKey(dataDir, env.AEVORA_VAULT_KEY),
    shellDir: env.AEVORA_SHELL_DIR ? resolve(env.AEVORA_SHELL_DIR) : undefined,
    upstream: {
      anthropic: env.AEVORA_UPSTREAM_ANTHROPIC ?? "https://api.anthropic.com",
      openai: env.AEVORA_UPSTREAM_OPENAI ?? "https://api.openai.com/v1",
    },
    trustProxy: env.AEVORA_TRUST_PROXY === "1",
    storeKey: env.AEVORA_STORE_KEY || undefined,
    seedDir: env.AEVORA_SEED_DIR === "none" ? undefined
      : env.AEVORA_SEED_DIR ? resolve(env.AEVORA_SEED_DIR)
      : fileURLToPath(new URL("../../../examples/apps", import.meta.url)),
    ...overrides,
  };
}
