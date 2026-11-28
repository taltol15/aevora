import { mkdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { randomBytes, scryptSync } from "node:crypto";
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
  /** Running in production (NODE_ENV=production or on Railway). */
  production: boolean;
  /** Where people open Aevora, for logs (first allowed origin). */
  publicUrl: string;
  /** Who can create an account: anyone, or only people with an invite from the owner. */
  registration: "open" | "invite";
  ai: AevoraAIConfig;
}

export interface AevoraAIConfig {
  /** The server's own Anthropic key. Managed Aevora AI is off without it. */
  anthropicKey?: string;
  /** Model for quick work (apps, short answers). */
  fastModel: string;
  /** Model for the intent bar and anything that needs reasoning. */
  smartModel: string;
  /** Spend caps, in US dollars. */
  memberDailyUsd: number;
  ownerDailyUsd: number;
  monthlyUsd: number;
}

export class ConfigError extends Error {}

const money = (v: string | undefined, fallback: number) => {
  if (v === undefined || v === "") return fallback;
  const n = Number(v);
  if (!Number.isFinite(n) || n < 0) throw new ConfigError(`Spend limits must be dollar amounts like 0.5 (got "${v}")`);
  return n;
};

/** Railway sets these on every deployment. */
const onRailway = (env: NodeJS.ProcessEnv) =>
  Boolean(env.RAILWAY_ENVIRONMENT_ID || env.RAILWAY_ENVIRONMENT_NAME || env.RAILWAY_PROJECT_ID);

/**
 * The vault key: either 32 random bytes in base64 (openssl rand -base64 32), or
 * any passphrase of 32+ characters, stretched with scrypt.
 */
export function parseVaultKey(value: string): Buffer {
  const trimmed = value.trim();
  const raw = /^[A-Za-z0-9+/]{43}=$/.test(trimmed) ? Buffer.from(trimmed, "base64") : null;
  if (raw && raw.length === 32) return raw;
  if (trimmed.length < 32) {
    throw new ConfigError("AEVORA_VAULT_KEY is too short. Use 32+ random characters (e.g. from a password manager) or `openssl rand -base64 32`.");
  }
  return scryptSync(trimmed, "aevora-vault-key-v1", 32);
}

function loadVaultKey(dataDir: string, fromEnv: string | undefined, production: boolean): Buffer {
  if (fromEnv) return parseVaultKey(fromEnv);
  if (production) {
    throw new ConfigError(
      "AEVORA_VAULT_KEY is not set. It encrypts the AI key vault and must stay the same across deploys. " +
        "Set it to 32+ random characters in your hosting provider's variables.",
    );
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
  const railway = onRailway(env);
  const production = overrides.production ?? (env.NODE_ENV === "production" || railway);
  const databaseUrl = env.DATABASE_URL || undefined;
  if (production && !databaseUrl && !overrides.dataDir && !env.AEVORA_DATA_DIR) {
    throw new ConfigError("DATABASE_URL is not set. In production Aevora needs PostgreSQL (on Railway: add a Postgres database and reference its DATABASE_URL).");
  }
  // Where people open Aevora. On Railway the public domain is known automatically.
  const defaultOrigins = env.RAILWAY_PUBLIC_DOMAIN
    ? `https://${env.RAILWAY_PUBLIC_DOMAIN}`
    : `http://localhost:5173,http://localhost:${port}`;
  const origins = (env.AEVORA_ORIGINS || defaultOrigins)
    .split(",")
    .map((o) => o.trim().replace(/\/+$/, ""))
    .filter(Boolean);
  for (const o of origins) {
    let url: URL;
    try {
      url = new URL(o);
    } catch {
      throw new ConfigError(`AEVORA_ORIGINS has an invalid address: "${o}". Use full addresses like https://aevora.example.com`);
    }
    if (url.origin !== o) throw new ConfigError(`AEVORA_ORIGINS entries must be bare origins (no path): "${o}" → "${url.origin}"`);
  }
  return {
    port,
    databaseUrl,
    dataDir,
    origins,
    production,
    publicUrl: origins[0] ?? `http://localhost:${port}`,
    rpName: env.AEVORA_RP_NAME ?? "Aevora",
    vaultKey: overrides.vaultKey ?? loadVaultKey(dataDir, env.AEVORA_VAULT_KEY, production),
    shellDir: env.AEVORA_SHELL_DIR ? resolve(env.AEVORA_SHELL_DIR) : undefined,
    upstream: {
      anthropic: env.AEVORA_UPSTREAM_ANTHROPIC ?? "https://api.anthropic.com",
      openai: env.AEVORA_UPSTREAM_OPENAI ?? "https://api.openai.com/v1",
    },
    // Railway terminates HTTPS at its edge and forwards the client address.
    trustProxy: env.AEVORA_TRUST_PROXY === "1" || (railway && env.AEVORA_TRUST_PROXY !== "0"),
    registration:
      env.AEVORA_REGISTRATION === "open" || env.AEVORA_REGISTRATION === "invite"
        ? env.AEVORA_REGISTRATION
        : production ? "invite" : "open",
    ai: {
      anthropicKey: env.ANTHROPIC_API_KEY || undefined,
      fastModel: env.AEVORA_AI_FAST_MODEL || "claude-haiku-5-5",
      smartModel: env.AEVORA_AI_SMART_MODEL || "claude-opus-5-5",
      memberDailyUsd: money(env.AEVORA_AI_DAILY_USD, 0.5),
      ownerDailyUsd: money(env.AEVORA_AI_OWNER_DAILY_USD, 5),
      monthlyUsd: money(env.AEVORA_AI_MONTHLY_USD, 20),
    },
    storeKey: env.AEVORA_STORE_KEY || undefined,
    seedDir: env.AEVORA_SEED_DIR === "none" ? undefined
      : env.AEVORA_SEED_DIR ? resolve(env.AEVORA_SEED_DIR)
      : fileURLToPath(new URL("../../../examples/apps", import.meta.url)),
    ...overrides,
  };
}
