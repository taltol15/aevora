import { describe, expect, it } from "vitest";
import { ConfigError, loadConfig, parseVaultKey } from "./config.js";

const RAILWAY = {
  RAILWAY_ENVIRONMENT_ID: "env-1",
  RAILWAY_PUBLIC_DOMAIN: "aevora-production.up.railway.app",
  DATABASE_URL: "postgres://u:p@postgres.railway.internal:5432/railway",
  AEVORA_VAULT_KEY: "correct horse battery staple, but much much longer",
};

describe("config", () => {
  it("configures itself on Railway", () => {
    const c = loadConfig(RAILWAY);
    expect(c.production).toBe(true);
    expect(c.origins).toEqual(["https://aevora-production.up.railway.app"]);
    expect(c.trustProxy).toBe(true);
    expect(c.databaseUrl).toBe(RAILWAY.DATABASE_URL);
  });

  it("lets AEVORA_ORIGINS override the Railway domain (custom domains)", () => {
    const c = loadConfig({ ...RAILWAY, AEVORA_ORIGINS: "https://aevora.example.com, https://os.example.com/" });
    expect(c.origins).toEqual(["https://aevora.example.com", "https://os.example.com"]);
  });

  it("refuses to start in production without a vault key or a database", () => {
    expect(() => loadConfig({ ...RAILWAY, AEVORA_VAULT_KEY: "" })).toThrow(ConfigError);
    expect(() => loadConfig({ ...RAILWAY, DATABASE_URL: "" })).toThrow(/DATABASE_URL/);
    expect(() => loadConfig({ ...RAILWAY, AEVORA_ORIGINS: "aevora.example.com" })).toThrow(/invalid address/);
    expect(() => loadConfig({ ...RAILWAY, AEVORA_ORIGINS: "https://a.example.com/os" })).toThrow(/bare origins/);
  });

  it("accepts base64 keys and long passphrases, rejects short ones", () => {
    const b64 = Buffer.alloc(32, 7).toString("base64");
    expect(parseVaultKey(b64)).toEqual(Buffer.alloc(32, 7));
    const a = parseVaultKey("x".repeat(40));
    expect(a.length).toBe(32);
    expect(parseVaultKey("x".repeat(40))).toEqual(a);
    expect(() => parseVaultKey("short")).toThrow(/too short/);
  });

  it("stays relaxed in local development", () => {
    const c = loadConfig({}, { dataDir: "memory://" });
    expect(c.production).toBe(false);
    expect(c.origins).toContain("http://localhost:5173");
  });
});
