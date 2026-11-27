/**
 * The OS side of the app sandbox: builds the sandboxed document for an app
 * and answers its calls. The shell supplies the actual services; everything
 * about permissions, validation and limits lives here so it can be tested.
 */
import { networkHosts, type AnyPermission, type AppManifest, type Permission } from "./manifest.js";
import { BASE_CSS, sdkRuntime } from "./runtime.js";

export interface ThemeInfo {
  mode: "dark" | "light";
  vars: Record<string, string>;
}

/**
 * iframe sandbox flags. No same-origin (the app gets an opaque origin), no
 * popups, no top navigation. Forms are allowed so their submit events fire;
 * the CSP's form-action 'none' still stops any form from sending data.
 */
export const SANDBOX = "allow-scripts allow-forms";

export function contentSecurityPolicy(manifest: AppManifest): string {
  const hosts = networkHosts(manifest.permissions).map((h) => `https://${h}`);
  const net = hosts.length ? hosts.join(" ") : "'none'";
  return [
    "default-src 'none'",
    "script-src 'unsafe-inline' blob:",
    "style-src 'unsafe-inline'",
    `img-src data: blob:${hosts.length ? " " + hosts.join(" ") : ""}`,
    "media-src data: blob:",
    "font-src data:",
    `connect-src ${net}`,
    "worker-src blob:",
    "form-action 'none'",
    "base-uri 'none'",
    "frame-src 'none'",
  ].join("; ");
}

const escapeAttr = (s: string) => s.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");
const themeCss = (t: ThemeInfo) =>
  `:root{color-scheme:${t.mode};${Object.entries(t.vars).map(([k, v]) => `${k}:${v}`).join(";")}}`;

/** The full srcdoc for an app: our CSP, theme and SDK first, then the app's own HTML. */
export function buildSrcdoc(manifest: AppManifest, html: string, nonce: string, theme: ThemeInfo): string {
  const head = [
    `<meta charset="utf-8">`,
    `<meta http-equiv="Content-Security-Policy" content="${escapeAttr(contentSecurityPolicy(manifest))}">`,
    `<meta name="viewport" content="width=device-width, initial-scale=1">`,
    `<style>${BASE_CSS}</style>`,
    `<style>${themeCss(theme).replace(/</g, "\\3c ")}</style>`,
    `<script>${sdkRuntime(nonce)}</script>`,
  ].join("");
  const headTag = /<head(\s[^>]*)?>/i.exec(html);
  if (headTag) {
    const at = headTag.index + headTag[0].length;
    return html.slice(0, at) + head + html.slice(at);
  }
  return `<!doctype html><html><head>${head}</head><body>${html}</body></html>`;
}

/** What the OS provides to apps. The shell implements it. */
export interface HostServices {
  theme(): ThemeInfo;
  storageGet(key: string): unknown;
  storageSet(key: string, value: unknown): void;
  storageRemove(key: string): void;
  storageKeys(): string[];
  storageBytes(): number;
  filesList(dir: string): { name: string; path: string; type: "file" | "dir" }[];
  filesRead(path: string): string | null;
  filesWrite(path: string, content: string): void;
  filesRemove(path: string): void;
  notify(message: string): void;
  aiComplete(prompt: string, system?: string): Promise<string>;
  setTitle(title: string): void;
}

export class AppError extends Error {
  constructor(readonly code: "permission_denied" | "invalid_params" | "not_found" | "limit" | "unknown_method" | "failed", message: string) {
    super(message);
  }
}

const METHOD_PERMISSION: Record<string, Permission | null> = {
  "app.info": null,
  "window.setTitle": null,
  "storage.get": "storage",
  "storage.set": "storage",
  "storage.remove": "storage",
  "storage.keys": "storage",
  "files.list": "files.read",
  "files.read": "files.read",
  "files.write": "files.write",
  "files.remove": "files.write",
  notify: "notifications",
  "ai.complete": "ai",
};

export const APP_LIMITS = {
  storageKey: 200,
  storageValueBytes: 64 * 1024,
  storageTotalBytes: 1024 * 1024,
  fileBytes: 1024 * 1024,
  aiPromptChars: 20_000,
  aiPerMinute: 20,
  notifyPerMinute: 10,
};

const str = (v: unknown, name: string, max: number): string => {
  if (typeof v !== "string") throw new AppError("invalid_params", `${name} must be a string`);
  if (v.length > max) throw new AppError("limit", `${name} is too long (max ${max})`);
  return v;
};

const jsonBytes = (v: unknown) => new TextEncoder().encode(JSON.stringify(v) ?? "").length;

/** One handler per running app. `granted` is what the user approved at install time. */
export function createHostHandler(manifest: AppManifest, granted: readonly AnyPermission[], services: HostServices) {
  const allowed = new Set(granted.filter((p) => manifest.permissions.includes(p)));
  const windows: Record<string, number[]> = {};
  const rate = (bucket: string, max: number) => {
    const now = Date.now();
    const hits = (windows[bucket] ?? []).filter((t) => now - t < 60_000);
    if (hits.length >= max) throw new AppError("limit", `Too many ${bucket} requests. Try again in a minute.`);
    hits.push(now);
    windows[bucket] = hits;
  };

  return async function handle(method: string, rawParams: unknown): Promise<unknown> {
    if (!(method in METHOD_PERMISSION)) throw new AppError("unknown_method", `Unknown method ${method}`);
    const needed = METHOD_PERMISSION[method];
    if (needed && !allowed.has(needed)) {
      throw new AppError("permission_denied", `This app doesn't have the "${needed}" permission.`);
    }
    const p = (rawParams && typeof rawParams === "object" ? rawParams : {}) as Record<string, unknown>;

    switch (method) {
      case "app.info":
        return {
          app: { id: manifest.id, name: manifest.name, version: manifest.version },
          permissions: [...allowed],
          theme: services.theme(),
          locale: typeof navigator !== "undefined" ? navigator.language : "en",
        };
      case "window.setTitle":
        services.setTitle(str(p.title, "title", 80));
        return null;
      case "storage.get":
        return services.storageGet(str(p.key, "key", APP_LIMITS.storageKey)) ?? null;
      case "storage.set": {
        const key = str(p.key, "key", APP_LIMITS.storageKey);
        if (p.value === undefined) throw new AppError("invalid_params", "value is required (use remove to delete)");
        const bytes = jsonBytes(p.value);
        if (bytes > APP_LIMITS.storageValueBytes) throw new AppError("limit", "Value is larger than 64 KB");
        const current = jsonBytes(services.storageGet(key) ?? null);
        if (services.storageBytes() - current + bytes > APP_LIMITS.storageTotalBytes) {
          throw new AppError("limit", "This app's storage is full (1 MB)");
        }
        services.storageSet(key, JSON.parse(JSON.stringify(p.value)));
        return null;
      }
      case "storage.remove":
        services.storageRemove(str(p.key, "key", APP_LIMITS.storageKey));
        return null;
      case "storage.keys":
        return services.storageKeys();
      case "files.list":
        return services.filesList(str(p.dir ?? "/", "dir", 500));
      case "files.read": {
        const content = services.filesRead(str(p.path, "path", 500));
        if (content === null) throw new AppError("not_found", `No file at ${String(p.path)}`);
        return content;
      }
      case "files.write": {
        const path = str(p.path, "path", 500);
        if (!path.startsWith("/") || path.endsWith("/")) throw new AppError("invalid_params", "path must be an absolute file path");
        services.filesWrite(path, str(p.content, "content", APP_LIMITS.fileBytes));
        return null;
      }
      case "files.remove":
        services.filesRemove(str(p.path, "path", 500));
        return null;
      case "notify":
        rate("notify", APP_LIMITS.notifyPerMinute);
        services.notify(str(p.message, "message", 300));
        return null;
      case "ai.complete": {
        rate("ai", APP_LIMITS.aiPerMinute);
        const prompt = str(p.prompt, "prompt", APP_LIMITS.aiPromptChars);
        const system = p.system === undefined || p.system === null ? undefined : str(p.system, "system", 4000);
        try {
          return await services.aiComplete(prompt, system);
        } catch (err) {
          throw new AppError("failed", err instanceof Error ? err.message : String(err));
        }
      }
    }
    throw new AppError("unknown_method", method);
  };
}
