/**
 * Node-side packing: turn an app folder (manifest.json + index.html + local
 * scripts, styles and images) into a single-file Aevora app package.
 */
import { readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { extname, join, normalize, resolve, sep } from "node:path";
import { PACKAGE_FORMAT, validatePackage, type AppPackage } from "./package.js";

const MIME: Record<string, string> = {
  ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif",
  ".svg": "image/svg+xml", ".webp": "image/webp", ".ico": "image/x-icon",
  ".woff2": "font/woff2", ".woff": "font/woff", ".mp3": "audio/mpeg", ".wav": "audio/wav",
};

const isLocal = (ref: string) => !/^(?:[a-z][a-z0-9+.-]*:|\/\/|#)/i.test(ref);

export class PackError extends Error {
  constructor(readonly errors: string[]) {
    super(errors.join("\n"));
  }
}

export async function packDirectory(dir: string): Promise<AppPackage> {
  const root = resolve(dir);
  const inside = (ref: string) => {
    const full = normalize(join(root, ref.split(/[?#]/)[0]!));
    if (full !== root && !full.startsWith(root + sep)) throw new PackError([`"${ref}" points outside the app folder`]);
    return full;
  };

  const manifestPath = join(root, "manifest.json");
  if (!existsSync(manifestPath)) throw new PackError([`No manifest.json in ${root}`]);
  let manifest: unknown;
  try {
    manifest = JSON.parse(await readFile(manifestPath, "utf8"));
  } catch (err) {
    throw new PackError([`manifest.json is not valid JSON: ${(err as Error).message}`]);
  }
  const entry = join(root, "index.html");
  if (!existsSync(entry)) throw new PackError([`No index.html in ${root}`]);
  let html = await readFile(entry, "utf8");

  // <script src="./app.js"></script>  →  inline
  const scripts = [...html.matchAll(/<script\b([^>]*?)\bsrc=["']([^"']+)["']([^>]*)>\s*<\/script>/gi)];
  for (const m of scripts) {
    const ref = m[2]!;
    if (!isLocal(ref)) throw new PackError([`External script ${ref} is not allowed. Bundle it into the app.`]);
    const code = (await readFile(inside(ref), "utf8")).replace(/<\/script/gi, "<\\/script");
    const attrs = `${m[1] ?? ""}${m[3] ?? ""}`.replace(/\s+/g, " ").trim();
    html = html.replace(m[0], `<script${attrs ? " " + attrs : ""}>${code}</script>`);
  }
  // <link rel="stylesheet" href="./style.css">  →  <style>
  const links = [...html.matchAll(/<link\b[^>]*\brel=["']stylesheet["'][^>]*>/gi)];
  for (const m of links) {
    const href = /\bhref=["']([^"']+)["']/i.exec(m[0])?.[1];
    if (!href) continue;
    if (!isLocal(href)) throw new PackError([`External stylesheet ${href} is not allowed. Bundle it into the app.`]);
    const css = (await readFile(inside(href), "utf8")).replace(/<\/style/gi, "<\\/style");
    html = html.replace(m[0], `<style>${css}</style>`);
  }
  // Local images/media in src="" and url() become data: URIs.
  const toDataUri = async (ref: string) => {
    const mime = MIME[extname(ref.split(/[?#]/)[0]!).toLowerCase()];
    if (!mime) return null;
    const data = await readFile(inside(ref));
    return `data:${mime};base64,${data.toString("base64")}`;
  };
  for (const m of [...html.matchAll(/\b(src)=["']([^"']+)["']/gi)]) {
    if (!isLocal(m[2]!) || m[2]!.startsWith("data:")) continue;
    const uri = await toDataUri(m[2]!);
    if (uri) html = html.replace(m[0], `${m[1]}="${uri}"`);
  }
  for (const m of [...html.matchAll(/url\(\s*["']?([^"')]+)["']?\s*\)/gi)]) {
    if (!isLocal(m[1]!) || m[1]!.startsWith("data:")) continue;
    const uri = await toDataUri(m[1]!);
    if (uri) html = html.replace(m[0], `url("${uri}")`);
  }

  const result = validatePackage({ format: PACKAGE_FORMAT, manifest, html });
  if (!result.ok) throw new PackError(result.errors);
  return result.pkg;
}
