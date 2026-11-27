/**
 * An Aevora app package: the manifest plus the app's single HTML file
 * (scripts and styles inlined; the CLI does that for you).
 *
 * Integrity: the package digest is SHA-256 over a canonical serialization.
 * The Store signs that digest with its Ed25519 key, and the OS verifies the
 * signature before installing. Works the same in browsers and Node (WebCrypto).
 */
import { LIMITS, validateManifest, type AppManifest } from "./manifest.js";

export const PACKAGE_FORMAT = "aevora-app@1";

export interface AppPackage {
  format: typeof PACKAGE_FORMAT;
  manifest: AppManifest;
  html: string;
}

export type PackageResult = { ok: true; pkg: AppPackage } | { ok: false; errors: string[] };

export function validatePackage(raw: unknown): PackageResult {
  const p = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const errors: string[] = [];
  if (p.format !== PACKAGE_FORMAT) errors.push(`Not an Aevora app package (expected format "${PACKAGE_FORMAT}")`);
  const m = validateManifest(p.manifest);
  if (!m.ok) errors.push(...m.errors);
  if (typeof p.html !== "string" || !p.html.trim()) errors.push("The package has no HTML");
  else if (new TextEncoder().encode(p.html).length > LIMITS.htmlBytes) errors.push(`The app is larger than ${LIMITS.htmlBytes / 1024} KB`);
  if (errors.length || !m.ok) return { ok: false, errors };
  return { ok: true, pkg: { format: PACKAGE_FORMAT, manifest: m.manifest, html: p.html as string } };
}

/** Deterministic JSON: object keys sorted at every level. */
export function canonicalJson(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  if (value && typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>)
      .filter(([, v]) => v !== undefined)
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    return `{${entries.map(([k, v]) => `${JSON.stringify(k)}:${canonicalJson(v)}`).join(",")}}`;
  }
  return JSON.stringify(value);
}

const hex = (buf: ArrayBuffer) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
const b64 = {
  decode: (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0)),
};

export async function packageDigest(pkg: AppPackage): Promise<string> {
  const data = new TextEncoder().encode(canonicalJson({ format: pkg.format, manifest: pkg.manifest, html: pkg.html }));
  return hex(await crypto.subtle.digest("SHA-256", data));
}

/** Verify a Store signature (base64) over the package digest with the Store's raw Ed25519 public key (base64). */
export async function verifyPackageSignature(pkg: AppPackage, signature: string, publicKey: string): Promise<boolean> {
  try {
    const key = await crypto.subtle.importKey("raw", b64.decode(publicKey), { name: "Ed25519" }, false, ["verify"]);
    const digest = new TextEncoder().encode(await packageDigest(pkg));
    return await crypto.subtle.verify({ name: "Ed25519" }, key, b64.decode(signature), digest);
  } catch {
    return false;
  }
}
