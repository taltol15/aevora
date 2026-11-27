import { useEffect, useState } from "react";
import { basename, listDir, removePath, uniqueFilePath, writeFile } from "@aevora/core";
import { useOS } from "../store";

export function NotesApp({ windowId, initialPath }: { windowId: string; initialPath?: string }) {
  const vfs = useOS((s) => s.vfs);
  const setVfs = useOS((s) => s.setVfs);
  const updateWindow = useOS((s) => s.updateWindow);
  const notes = listDir(vfs, "/Notes").filter((e) => e.type === "file").sort((a, b) => b.modified - a.modified);
  const [current, setCurrent] = useState<string | undefined>(initialPath ?? notes[0]?.path);

  useEffect(() => {
    if (initialPath) setCurrent(initialPath);
  }, [initialPath]);

  const file = current ? vfs[current] : undefined;
  useEffect(() => {
    updateWindow(windowId, { title: file ? `Notes — ${basename(file.path).replace(/\.md$/, "")}` : "Notes" });
  }, [file?.path, windowId, updateWindow]);

  const create = () => {
    const path = uniqueFilePath(vfs, "/Notes", "Untitled");
    setVfs((t) => writeFile(t, path, ""));
    setCurrent(path);
  };

  return (
    <div className="app-split">
      <aside className="app-sidebar">
        <button className="ae-btn primary full" onClick={create}>+ New note</button>
        {notes.map((n) => (
          <button
            key={n.path}
            className={`side-item ${n.path === current ? "is-active" : ""}`}
            onClick={() => setCurrent(n.path)}
            dir="auto"
          >
            <span className="side-title">{n.name.replace(/\.md$/, "")}</span>
            <span className="side-sub ae-dim">{new Date(n.modified).toLocaleDateString()}</span>
          </button>
        ))}
      </aside>
      <div className="app-main">
        {file ? (
          <>
            <div className="notes-toolbar">
              <span className="ae-dim">{file.path}</span>
              <button
                className="ae-btn danger"
                onClick={() => {
                  setVfs((t) => removePath(t, file.path));
                  setCurrent(notes.find((n) => n.path !== file.path)?.path);
                }}
              >
                Delete
              </button>
            </div>
            <textarea
              className="notes-editor"
              dir="auto"
              value={file.content}
              placeholder="Start writing…"
              onChange={(e) => setVfs((t) => writeFile(t, file.path, e.target.value))}
            />
          </>
        ) : (
          <div className="app-empty ae-dim">No note selected.</div>
        )}
      </div>
    </div>
  );
}
