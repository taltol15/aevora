/**
 * The Aevora app manifest. Every app ships one, and it is validated in three
 * places with this same code: the developer CLI, the Store server, and the OS
 * before installing.
 */

export const PERMISSIONS = {
  storage: {
    title: "Save its own data",
    detail: "Keeps data for this app only. It syncs to your other devices.",
    risk: "low",
  },
  notifications: {
    title: "Show notifications",
    detail: "Can show short system notifications.",
    risk: "low",
  },
  "files.read": {
    title: "Read your files",
    detail: "Can read any file and note in your Aevora file system.",
    risk: "high",
  },
  "files.write": {
    title: "Create and change files",
    detail: "Can create, change and delete files in your Aevora file system.",
    risk: "high",
  },
  ai: {
    title: "Use your AI",
    detail: "Can send text to your AI provider. This uses your AI plan or key.",
    risk: "medium",
  },
} as const;

export type Permission = keyof typeof PERMISSIONS;
/** Network access is declared per host: "network:api.example.com". */
export type NetworkPermission = `network:${string}`;
export type AnyPermission = Permission | NetworkPermission;

export const CATEGORIES = ["productivity", "utilities", "creativity", "learning", "lifestyle", "developer", "fun"] as const;
export type Category = (typeof CATEGORIES)[number];

export interface AppManifest {
  /** Reverse-domain id, e.g. "dev.aevora.calculator". Owned by its first publisher. */
  id: string;
  name: string;
  version: string;
  /** One emoji. */
  icon: string;
  description: string;
  category: Category;
  author: string;
  permissions: AnyPermission[];
  /** Preferred window size. */
  window?: { width?: number; height?: number };
}

export const LIMITS = {
  htmlBytes: 512 * 1024,
  description: 600,
  name: 40,
};

const ID = /^[a-z][a-z0-9-]*(\.[a-z0-9][a-z0-9-]*){2,}$/;
const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const HOST = /^(?=.{1,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$/;

export const isPermission = (p: string): p is Permission => p in PERMISSIONS;
export const networkHosts = (perms: readonly string[]) =>
  perms.filter((p) => p.startsWith("network:")).map((p) => p.slice("network:".length));

export type ValidationResult = { ok: true; manifest: AppManifest } | { ok: false; errors: string[] };

/** Validate an untrusted manifest. Returns a clean copy with only known fields. */
export function validateManifest(raw: unknown): ValidationResult {
  const m = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const errors: string[] = [];
  const str = (k: string, max: number) => {
    const v = m[k];
    if (typeof v !== "string" || !v.trim()) {
      errors.push(`"${k}" is required`);
      return "";
    }
    if (v.length > max) errors.push(`"${k}" is longer than ${max} characters`);
    return v.trim();
  };

  const id = str("id", 100);
  if (id && !ID.test(id)) errors.push(`"id" must look like "com.example.my-app" (lowercase, at least 3 parts)`);
  const name = str("name", LIMITS.name);
  const version = str("version", 20);
  if (version && !SEMVER.test(version)) errors.push(`"version" must be like 1.0.0`);
  const icon = str("icon", 16);
  const description = str("description", LIMITS.description);
  const author = str("author", 60);
  const category = m.category;
  if (typeof category !== "string" || !(CATEGORIES as readonly string[]).includes(category)) {
    errors.push(`"category" must be one of: ${CATEGORIES.join(", ")}`);
  }

  const permissions: AnyPermission[] = [];
  if (m.permissions !== undefined && !Array.isArray(m.permissions)) errors.push(`"permissions" must be a list`);
  for (const p of Array.isArray(m.permissions) ? m.permissions : []) {
    if (typeof p !== "string") {
      errors.push("Every permission must be a string");
    } else if (isPermission(p)) {
      if (!permissions.includes(p)) permissions.push(p);
    } else if (p.startsWith("network:")) {
      const host = p.slice(8);
      if (!HOST.test(host)) errors.push(`"${p}": network permissions name one exact host, e.g. network:api.example.com`);
      else if (!permissions.includes(p as NetworkPermission)) permissions.push(p as NetworkPermission);
    } else {
      errors.push(`Unknown permission "${p}". Known: ${Object.keys(PERMISSIONS).join(", ")}, network:<host>`);
    }
  }

  let window: AppManifest["window"];
  if (m.window && typeof m.window === "object") {
    const w = m.window as Record<string, unknown>;
    const dim = (v: unknown, min: number, max: number) =>
      typeof v === "number" && Number.isFinite(v) ? Math.round(Math.min(max, Math.max(min, v))) : undefined;
    window = { width: dim(w.width, 280, 1600), height: dim(w.height, 200, 1200) };
  }

  if (errors.length) return { ok: false, errors };
  return {
    ok: true,
    manifest: {
      id, name, version, icon, description, author,
      category: category as Category,
      permissions,
      ...(window ? { window } : {}),
    },
  };
}

/** -1 / 0 / 1 like a sort comparator. */
export function compareVersions(a: string, b: string): number {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d) return d < 0 ? -1 : 1;
  }
  return 0;
}

/** Plain-language description of a permission for consent screens. */
export function describePermission(p: AnyPermission): { title: string; detail: string; risk: "low" | "medium" | "high" } {
  if (isPermission(p)) return PERMISSIONS[p];
  return {
    title: `Connect to ${p.slice(8)}`,
    detail: `Can send and receive data from ${p.slice(8)} only.`,
    risk: "medium",
  };
}
