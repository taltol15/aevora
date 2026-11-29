/**
 * Files over plain HTTP, for devices that don't speak Aevora Sync (the
 * Aevora Kernel). Reads and writes go to the same live document as sync, so
 * a file written here shows up at once on every connected device.
 *
 *   GET    /api/files                 → { files: [{ path, size, modified }] }
 *   GET    /api/files/content?path=…  → the file, as text
 *   PUT    /api/files/content?path=…  ← the new content (text, ≤ 1 MiB)
 *   DELETE /api/files/content?path=…
 *
 * And live, over a WebSocket (see SyncHub.handleFilesUpgrade):
 *
 *   /api/files/live?folder=/Kernel   with Authorization: Bearer <token>
 *   server → { type: "snapshot", files: [{ path, content, modified }] }, then
 *            { type: "put", path, content, modified } | { type: "delete", path }
 *   client → { type: "put", path, content } | { type: "delete", path }
 */
import { Hono } from "hono";
import { Y, filesMap, setText } from "@aevora/sync";
import { normalizePath } from "@aevora/core";
import type { Db } from "./db.js";
import { requireUser, type AppEnv } from "./sessions.js";
import type { SyncHub } from "./sync-hub.js";

const MAX_FILE = 1024 * 1024;

/** A clean absolute path, or null. */
export function cleanPath(raw: string | undefined): string | null {
  if (!raw || raw.length > 512 || /[\u0000-\u001f]/.test(raw)) return null;
  if (raw.split("/").some((seg) => seg === "..")) return null;
  const path = normalizePath(raw);
  return path === "/" ? null : path;
}

export function filesRoutes(db: Db, hub: SyncHub) {
  const app = new Hono<AppEnv>();
  app.use("*", requireUser(db));

  app.get("/", async (c) => {
    const files = await hub.withDoc(c.get("user").userId, (doc) => {
      const out: { path: string; size: number; modified: number }[] = [];
      filesMap(doc).forEach((entry, path) => {
        const content = entry.get("content");
        const text = content instanceof Y.Text ? content.toString() : "";
        out.push({ path, size: new TextEncoder().encode(text).length, modified: Number(entry.get("modified") ?? 0) });
      });
      return out.sort((a, b) => a.path.localeCompare(b.path));
    });
    return c.json({ files });
  });

  app.get("/content", async (c) => {
    const path = cleanPath(c.req.query("path"));
    if (!path) return c.json({ error: "Give a path like /Documents/note.txt" }, 400);
    const text = await hub.withDoc(c.get("user").userId, (doc) => {
      const content = filesMap(doc).get(path)?.get("content");
      return content instanceof Y.Text ? content.toString() : null;
    });
    if (text === null) return c.json({ error: "No such file" }, 404);
    return c.text(text);
  });

  app.put("/content", async (c) => {
    const path = cleanPath(c.req.query("path"));
    if (!path) return c.json({ error: "Give a path like /Documents/note.txt" }, 400);
    const body = await c.req.arrayBuffer();
    if (body.byteLength > MAX_FILE) return c.json({ error: "Files are at most 1 MiB" }, 413);
    const text = new TextDecoder().decode(body);
    const modified = Date.now();
    await hub.withDoc(c.get("user").userId, (doc) => {
      const files = filesMap(doc);
      const entry = files.get(path);
      if (!entry) {
        const fresh = new Y.Map<Y.Text | number>();
        fresh.set("content", new Y.Text(text));
        fresh.set("modified", modified);
        files.set(path, fresh);
        return;
      }
      const content = entry.get("content");
      if (content instanceof Y.Text) setText(content, text);
      else entry.set("content", new Y.Text(text));
      entry.set("modified", modified);
    });
    return c.json({ ok: true, path, modified });
  });

  app.delete("/content", async (c) => {
    const path = cleanPath(c.req.query("path"));
    if (!path) return c.json({ error: "Give a path like /Documents/note.txt" }, 400);
    const existed = await hub.withDoc(c.get("user").userId, (doc) => {
      const files = filesMap(doc);
      const had = files.has(path);
      files.delete(path);
      return had;
    });
    return existed ? c.json({ ok: true }) : c.json({ error: "No such file" }, 404);
  });

  return app;
}
