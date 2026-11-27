import { useState } from "react";
import { dirname, listDir, removePath } from "@aevora/core";
import { useOS } from "../store";

const fileIcon = (name: string) => (name.endsWith(".md") ? "📝" : name.endsWith(".txt") ? "📄" : "📦");

export function FilesApp() {
  const vfs = useOS((s) => s.vfs);
  const setVfs = useOS((s) => s.setVfs);
  const openWindow = useOS((s) => s.openWindow);
  const [cwd, setCwd] = useState("/");
  const [preview, setPreview] = useState<string | null>(null);
  const entries = listDir(vfs, cwd);
  const crumbs = cwd === "/" ? [] : cwd.slice(1).split("/");

  return (
    <div className="app-files">
      <div className="files-bar">
        <button className="ae-btn" disabled={cwd === "/"} onClick={() => { setCwd(dirname(cwd)); setPreview(null); }}>←</button>
        <button className="crumb" onClick={() => setCwd("/")}>Aevora</button>
        {crumbs.map((c, i) => (
          <span key={i}>
            <span className="ae-dim"> / </span>
            <button className="crumb" onClick={() => setCwd("/" + crumbs.slice(0, i + 1).join("/"))}>{c}</button>
          </span>
        ))}
      </div>
      <div className="files-body">
        <div className="files-grid">
          {entries.map((e) => (
            <button
              key={e.path}
              className={`file-tile ${preview === e.path ? "is-active" : ""}`}
              onClick={() => (e.type === "dir" ? (setCwd(e.path), setPreview(null)) : setPreview(e.path))}
              onDoubleClick={() => e.type === "file" && e.path.startsWith("/Notes/") && openWindow("notes", { arg: e.path })}
              dir="auto"
            >
              <span className="file-icon">{e.type === "dir" ? "📁" : fileIcon(e.name)}</span>
              <span className="file-name">{e.name}</span>
              <span className="ae-dim file-meta">{e.type === "dir" ? `${e.size} item${e.size === 1 ? "" : "s"}` : `${e.size} B`}</span>
            </button>
          ))}
          {entries.length === 0 && <div className="ae-dim">Empty folder.</div>}
        </div>
        {preview && vfs[preview] && (
          <aside className="files-preview">
            <div className="files-preview-head">
              <b dir="auto">{preview.split("/").pop()}</b>
              <button
                className="ae-btn danger"
                onClick={() => { setVfs((t) => removePath(t, preview)); setPreview(null); }}
              >
                Delete
              </button>
            </div>
            <pre dir="auto">{vfs[preview]!.content}</pre>
          </aside>
        )}
      </div>
    </div>
  );
}
