/**
 * Aevora virtual file system. Pure functions over a flat map of absolute
 * paths, so the same structure can live in browser storage today and be
 * synced through Aevora Sync / Cloud later.
 */

export interface VFile {
  path: string;
  content: string;
  modified: number;
}

export type VfsTree = Record<string, VFile>;

export function normalizePath(path: string): string {
  const parts: string[] = [];
  for (const seg of path.split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === "..") parts.pop();
    else parts.push(seg);
  }
  return "/" + parts.join("/");
}

export function resolvePath(cwd: string, path: string): string {
  return normalizePath(path.startsWith("/") ? path : `${cwd}/${path}`);
}

export const basename = (p: string) => normalizePath(p).split("/").pop() || "/";
export const dirname = (p: string) => {
  const n = normalizePath(p);
  const i = n.lastIndexOf("/");
  return i <= 0 ? "/" : n.slice(0, i);
};

export interface DirEntry {
  name: string;
  path: string;
  type: "file" | "dir";
  modified: number;
  size: number;
}

/** List the direct children of a directory. Directories are implied by file paths. */
export function listDir(tree: VfsTree, dir: string): DirEntry[] {
  const base = normalizePath(dir);
  const prefix = base === "/" ? "/" : base + "/";
  const out = new Map<string, DirEntry>();
  for (const file of Object.values(tree)) {
    if (!file.path.startsWith(prefix)) continue;
    const rest = file.path.slice(prefix.length);
    const [head, ...tail] = rest.split("/");
    if (!head) continue;
    const path = prefix + head;
    if (tail.length === 0) {
      out.set(path, { name: head, path, type: "file", modified: file.modified, size: file.content.length });
    } else {
      const existing = out.get(path);
      out.set(path, {
        name: head,
        path,
        type: "dir",
        modified: Math.max(existing?.modified ?? 0, file.modified),
        size: (existing?.size ?? 0) + 1,
      });
    }
  }
  return [...out.values()].sort((a, b) =>
    a.type === b.type ? a.name.localeCompare(b.name) : a.type === "dir" ? -1 : 1,
  );
}

export function isDir(tree: VfsTree, path: string): boolean {
  const n = normalizePath(path);
  if (n === "/") return true;
  return Object.keys(tree).some((p) => p.startsWith(n + "/"));
}

export function writeFile(tree: VfsTree, path: string, content: string, now = Date.now()): VfsTree {
  const p = normalizePath(path);
  return { ...tree, [p]: { path: p, content, modified: now } };
}

export function removePath(tree: VfsTree, path: string): VfsTree {
  const p = normalizePath(path);
  const next: VfsTree = {};
  for (const [k, v] of Object.entries(tree)) {
    if (k !== p && !k.startsWith(p + "/")) next[k] = v;
  }
  return next;
}

/** Make a file name safe and unique inside `dir`. */
export function uniqueFilePath(tree: VfsTree, dir: string, title: string, ext = ".md"): string {
  const safe = title.replace(/[\/\\:*?"<>|]+/g, " ").replace(/\s+/g, " ").trim().slice(0, 60) || "Untitled";
  let candidate = normalizePath(`${dir}/${safe}${ext}`);
  for (let i = 2; tree[candidate]; i++) candidate = normalizePath(`${dir}/${safe} ${i}${ext}`);
  return candidate;
}

export function seedTree(now = Date.now()): VfsTree {
  let t: VfsTree = {};
  t = writeFile(t, "/Notes/Welcome to Aevora.md",
    "# Welcome to Aevora\n\nThis note lives in /Notes. Everything you write here is part of your Aevora file system.\n\nTry the intent bar (Ctrl/⌘ + K):\n- “make it feel like a calm forest”\n- “plan my week as a checklist”\n- “timer 25 minutes”\n", now);
  t = writeFile(t, "/Documents/Roadmap.md",
    "# Aevora roadmap\n\n1. Core + OS shell (this)\n2. ID + Cloud + Sync\n3. Store + SDK\n4. Aevora AI service\n5. Aevora Kernel (Rust)\n", now);
  t = writeFile(t, "/System/version.txt", "Aevora OS 0.4.0 \"Intelligence\"\n", now);
  return t;
}
