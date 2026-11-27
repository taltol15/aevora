/**
 * The shape of a user's synced state, as one Yjs document.
 *
 *   files     Y.Map<path, Y.Map{ content: Y.Text, modified: number }>
 *   settings  Y.Map<"theme" | "ai", JSON>
 *   spaces    Y.Map<name, JSON>
 *
 * File contents are Y.Text so edits from two devices to the same note merge
 * character by character instead of one overwriting the other. Settings and
 * spaces are small JSON values where last-writer-wins is the right behavior.
 *
 * Open windows are deliberately NOT synced: a phone and a desktop need
 * different layouts. Spaces are how you carry a layout between devices.
 */
import * as Y from "yjs";
import type { VfsTree } from "@aevora/core";

export const FILES = "files";
export const SETTINGS = "settings";
export const SPACES = "spaces";

export type FileEntry = Y.Map<Y.Text | number>;

export const filesMap = (doc: Y.Doc) => doc.getMap<FileEntry>(FILES);
export const settingsMap = (doc: Y.Doc) => doc.getMap<unknown>(SETTINGS);
export const spacesMap = (doc: Y.Doc) => doc.getMap<unknown>(SPACES);

/** True when the document holds any user state at all. */
export function hasState(doc: Y.Doc): boolean {
  return filesMap(doc).size > 0 || settingsMap(doc).size > 0 || spacesMap(doc).size > 0 || doc.getMap(APPS).size > 0;
}

/** Replace a Y.Text's content with the smallest delete + insert (shared prefix/suffix kept). */
export function setText(text: Y.Text, next: string): void {
  const prev = text.toString();
  if (prev === next) return;
  let start = 0;
  const max = Math.min(prev.length, next.length);
  while (start < max && prev.charCodeAt(start) === next.charCodeAt(start)) start++;
  let endPrev = prev.length;
  let endNext = next.length;
  while (endPrev > start && endNext > start && prev.charCodeAt(endPrev - 1) === next.charCodeAt(endNext - 1)) {
    endPrev--;
    endNext--;
  }
  if (endPrev > start) text.delete(start, endPrev - start);
  if (endNext > start) text.insert(start, next.slice(start, endNext));
}

export function readFiles(doc: Y.Doc): VfsTree {
  const tree: VfsTree = {};
  filesMap(doc).forEach((entry, path) => {
    const content = entry.get("content");
    const modified = entry.get("modified");
    tree[path] = {
      path,
      content: content instanceof Y.Text ? content.toString() : "",
      modified: typeof modified === "number" ? modified : 0,
    };
  });
  return tree;
}

function writeFile(doc: Y.Doc, path: string, content: string, modified: number): void {
  const files = filesMap(doc);
  let entry = files.get(path);
  if (!entry) {
    entry = new Y.Map();
    entry.set("content", new Y.Text(content));
    entry.set("modified", modified);
    files.set(path, entry);
    return;
  }
  const text = entry.get("content");
  if (text instanceof Y.Text) setText(text, content);
  else entry.set("content", new Y.Text(content));
  if (entry.get("modified") !== modified) entry.set("modified", modified);
}

/** Apply the difference between two VFS snapshots to the document. Call inside a transaction. */
export function applyFilesDiff(doc: Y.Doc, prev: VfsTree, next: VfsTree): void {
  const files = filesMap(doc);
  for (const path of Object.keys(prev)) {
    if (!(path in next)) files.delete(path);
  }
  for (const [path, file] of Object.entries(next)) {
    const before = prev[path];
    if (!before || before.content !== file.content || before.modified !== file.modified || !files.has(path)) {
      writeFile(doc, path, file.content, file.modified);
    }
  }
}

/** Add files from `tree` that the document doesn't have yet (used when a device joins an account). */
export function mergeMissingFiles(doc: Y.Doc, tree: VfsTree): number {
  const files = filesMap(doc);
  let added = 0;
  for (const file of Object.values(tree)) {
    if (!files.has(file.path)) {
      writeFile(doc, file.path, file.content, file.modified);
      added++;
    }
  }
  return added;
}

const sameJson = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

export function readSetting<T>(doc: Y.Doc, key: string): T | undefined {
  return settingsMap(doc).get(key) as T | undefined;
}

/** Write a JSON setting only if it actually changed (avoids needless sync traffic). */
export function writeSetting(doc: Y.Doc, key: string, value: unknown): void {
  const map = settingsMap(doc);
  if (!sameJson(map.get(key), value)) map.set(key, value);
}

export function readSpaces<T extends { name: string }>(doc: Y.Doc): T[] {
  const out: T[] = [];
  spacesMap(doc).forEach((v) => out.push(v as T));
  return out.sort((a, b) => a.name.localeCompare(b.name));
}

export function writeSpaces<T extends { name: string }>(doc: Y.Doc, spaces: T[]): void {
  const map = spacesMap(doc);
  const names = new Set(spaces.map((s) => s.name));
  for (const key of [...map.keys()]) if (!names.has(key)) map.delete(key);
  for (const s of spaces) if (!sameJson(map.get(s.name), s)) map.set(s.name, s);
}

// ── Installed apps and their data ─────────────────────────────────────
export const APPS = "apps";
export const APPDATA = "appdata";

export const appsMap = (doc: Y.Doc) => doc.getMap<unknown>(APPS);
export const appDataMap = (doc: Y.Doc) => doc.getMap<Y.Map<unknown>>(APPDATA);

/** Installed apps keyed by app id (values are small JSON records). */
export function readApps<T>(doc: Y.Doc): Record<string, T> {
  const out: Record<string, T> = {};
  appsMap(doc).forEach((v, k) => (out[k] = v as T));
  return out;
}

export function writeApps(doc: Y.Doc, apps: Record<string, unknown>): void {
  const map = appsMap(doc);
  for (const key of [...map.keys()]) if (!(key in apps)) map.delete(key);
  for (const [id, app] of Object.entries(apps)) if (!sameJson(map.get(id), app)) map.set(id, app);
}

export type AppData = Record<string, Record<string, unknown>>;

export function readAppData(doc: Y.Doc): AppData {
  const out: AppData = {};
  appDataMap(doc).forEach((inner, appId) => {
    const values: Record<string, unknown> = {};
    inner.forEach((v, k) => (values[k] = v));
    out[appId] = values;
  });
  return out;
}

/**
 * Apply app-data changes per key, so two devices changing different keys of
 * the same app both keep their change.
 */
export function applyAppDataDiff(doc: Y.Doc, prev: AppData, next: AppData): void {
  const map = appDataMap(doc);
  for (const appId of Object.keys(prev)) if (!(appId in next)) map.delete(appId);
  for (const [appId, values] of Object.entries(next)) {
    const before = prev[appId] ?? {};
    if (before === values && map.has(appId)) continue;
    let inner = map.get(appId);
    if (!inner) {
      inner = new Y.Map();
      map.set(appId, inner);
    }
    for (const key of Object.keys(before)) if (!(key in values)) inner.delete(key);
    for (const [key, value] of Object.entries(values)) {
      if (!sameJson(before[key], value) || !inner.has(key)) inner.set(key, value);
    }
  }
}
