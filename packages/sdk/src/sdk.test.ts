import { describe, expect, it } from "vitest";
import { generateKeyPairSync, sign } from "node:crypto";
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  APP_LIMITS, buildSrcdoc, compareVersions, contentSecurityPolicy, createHostHandler, packageDigest,
  validateManifest, validatePackage, verifyPackageSignature, type AppManifest, type HostServices,
} from "./index.js";
import { packDirectory, PackError } from "./pack.js";

const manifest: AppManifest = {
  id: "dev.aevora.test-app",
  name: "Test",
  version: "1.2.3",
  icon: "🧪",
  description: "A test app",
  category: "utilities",
  author: "Aevora",
  permissions: ["storage", "network:api.example.com"],
};

function services(): HostServices & { data: Map<string, unknown>; notes: string[] } {
  const data = new Map<string, unknown>();
  const notes: string[] = [];
  return {
    data, notes,
    theme: () => ({ mode: "dark", vars: { "--ae-accent": "#123456" } }),
    storageGet: (k) => data.get(k),
    storageSet: (k, v) => void data.set(k, v),
    storageRemove: (k) => void data.delete(k),
    storageKeys: () => [...data.keys()],
    storageBytes: () => JSON.stringify([...data.values()]).length,
    filesList: () => [],
    filesRead: () => "secret",
    filesWrite: () => undefined,
    filesRemove: () => undefined,
    notify: (m) => void notes.push(m),
    aiComplete: async (p) => `echo:${p}`,
    setTitle: () => undefined,
  };
}

describe("manifest", () => {
  it("accepts a valid manifest and drops unknown fields", () => {
    const r = validateManifest({ ...manifest, evil: "<script>", permissions: ["storage", "storage"] });
    expect(r.ok && r.manifest).toEqual({ ...manifest, permissions: ["storage"] });
  });

  it("rejects bad ids, versions and permissions", () => {
    const r = validateManifest({ ...manifest, id: "Test", version: "1.0", permissions: ["camera", "network:*.example.com"] });
    expect(r.ok).toBe(false);
    expect(!r.ok && r.errors.join(" ")).toMatch(/id.*version.*camera.*exact host/s);
  });

  it("compares versions numerically", () => {
    expect(compareVersions("1.10.0", "1.9.9")).toBe(1);
    expect(compareVersions("2.0.0", "2.0.0")).toBe(0);
  });
});

describe("package signing", () => {
  it("verifies a Store signature and detects tampering", async () => {
    const pkg = { format: "aevora-app@1" as const, manifest, html: "<p>hi</p>" };
    const { publicKey, privateKey } = generateKeyPairSync("ed25519");
    const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32).toString("base64");
    const sig = sign(null, Buffer.from(await packageDigest(pkg)), privateKey).toString("base64");
    expect(await verifyPackageSignature(pkg, sig, raw)).toBe(true);
    expect(await verifyPackageSignature({ ...pkg, html: "<p>evil</p>" }, sig, raw)).toBe(false);
    expect(await verifyPackageSignature(pkg, "garbage", raw)).toBe(false);
  });

  it("digest ignores key order", async () => {
    const a = { format: "aevora-app@1" as const, manifest, html: "x" };
    const reordered = JSON.parse(JSON.stringify({ html: "x", manifest: { ...manifest }, format: "aevora-app@1" }));
    expect(await packageDigest(a)).toBe(await packageDigest(reordered));
  });

  it("limits package size", () => {
    const r = validatePackage({ format: "aevora-app@1", manifest, html: "x".repeat(600 * 1024) });
    expect(!r.ok && r.errors[0]).toMatch(/larger than/);
  });
});

describe("sandbox document", () => {
  it("allows network only to declared hosts", () => {
    const csp = contentSecurityPolicy(manifest);
    expect(csp).toContain("connect-src https://api.example.com");
    expect(contentSecurityPolicy({ ...manifest, permissions: [] })).toContain("connect-src 'none'");
    expect(csp).toContain("default-src 'none'");
    expect(csp).toContain("form-action 'none'");
  });

  it("puts the CSP before any app code", () => {
    const doc = buildSrcdoc(manifest, `<!doctype html><html><head><script>steal()</script></head><body></body></html>`, "n1", {
      mode: "dark",
      vars: { "--ae-accent": "#fff" },
    });
    expect(doc.indexOf("Content-Security-Policy")).toBeLessThan(doc.indexOf("steal()"));
    expect(doc).toContain('"n1"');
  });

  it("wraps fragments into a full document", () => {
    const doc = buildSrcdoc(manifest, "<p>hi</p>", "n", { mode: "light", vars: {} });
    expect(doc.startsWith("<!doctype html><html><head>")).toBe(true);
    expect(doc).toContain("<body><p>hi</p></body>");
  });
});

describe("host handler", () => {
  it("enforces declared and granted permissions", async () => {
    const s = services();
    const handle = createHostHandler(manifest, ["storage"], s);
    await handle("storage.set", { key: "a", value: { n: 1 } });
    expect(await handle("storage.get", { key: "a" })).toEqual({ n: 1 });
    await expect(handle("files.read", { path: "/x" })).rejects.toMatchObject({ code: "permission_denied" });
    await expect(handle("notify", { message: "x" })).rejects.toMatchObject({ code: "permission_denied" });
    // Granting something the manifest didn't declare has no effect.
    const sneaky = createHostHandler(manifest, ["storage", "files.read"], s);
    await expect(sneaky("files.read", { path: "/x" })).rejects.toMatchObject({ code: "permission_denied" });
  });

  it("validates params and enforces limits", async () => {
    const s = services();
    const handle = createHostHandler({ ...manifest, permissions: ["storage", "ai"] }, ["storage", "ai"], s);
    await expect(handle("storage.get", { key: 5 })).rejects.toMatchObject({ code: "invalid_params" });
    await expect(handle("storage.set", { key: "k", value: "x".repeat(APP_LIMITS.storageValueBytes) })).rejects.toMatchObject({ code: "limit" });
    await expect(handle("format.disk", {})).rejects.toMatchObject({ code: "unknown_method" });
    for (let i = 0; i < APP_LIMITS.aiPerMinute; i++) await handle("ai.complete", { prompt: "hi" });
    await expect(handle("ai.complete", { prompt: "hi" })).rejects.toMatchObject({ code: "limit" });
  });

  it("reports app info without needing permissions", async () => {
    const info = (await createHostHandler(manifest, [], services())("app.info", {})) as { app: { id: string }; permissions: string[] };
    expect(info.app.id).toBe(manifest.id);
    expect(info.permissions).toEqual([]);
  });
});

describe("pack", () => {
  it("inlines local scripts, styles and images", async () => {
    const dir = mkdtempSync(join(tmpdir(), "aevora-pack-"));
    writeFileSync(join(dir, "manifest.json"), JSON.stringify(manifest));
    writeFileSync(join(dir, "index.html"), `<html><head><link rel="stylesheet" href="./s.css"></head><body><img src="img/a.png"><script src="./a.js"></script></body></html>`);
    writeFileSync(join(dir, "s.css"), "body{color:red}");
    writeFileSync(join(dir, "a.js"), "console.log('</script>')");
    mkdirSync(join(dir, "img"));
    writeFileSync(join(dir, "img", "a.png"), Buffer.from([137, 80, 78, 71]));
    const pkg = await packDirectory(dir);
    expect(pkg.html).toContain("<style>body{color:red}</style>");
    expect(pkg.html).toContain("console.log('<\\/script>')");
    expect(pkg.html).toContain('src="data:image/png;base64,');
  });

  it("refuses external scripts and paths outside the folder", async () => {
    const dir = mkdtempSync(join(tmpdir(), "aevora-pack-"));
    writeFileSync(join(dir, "manifest.json"), JSON.stringify(manifest));
    writeFileSync(join(dir, "index.html"), `<script src="https://cdn.example.com/x.js"></script>`);
    await expect(packDirectory(dir)).rejects.toBeInstanceOf(PackError);
    writeFileSync(join(dir, "index.html"), `<script src="../../etc/passwd"></script>`);
    await expect(packDirectory(dir)).rejects.toThrow(/outside the app folder/);
  });
});
