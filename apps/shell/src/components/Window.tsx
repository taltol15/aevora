import { useRef, type PointerEvent as RPointerEvent, type ReactNode } from "react";
import { DOCK_SPACE, TOPBAR_H, useOS, type WindowState } from "../store";

type Edge = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
const EDGES: Edge[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];
const MIN_W = 280;
const MIN_H = 180;

export function Window({ win, mobile, children }: { win: WindowState; mobile: boolean; children: ReactNode }) {
  const focusWindow = useOS((s) => s.focusWindow);
  const updateWindow = useOS((s) => s.updateWindow);
  const closeWindow = useOS((s) => s.closeWindow);
  const focused = useOS((s) => s.focusedId === win.id);
  const drag = useRef<{ sx: number; sy: number; x: number; y: number; w: number; h: number; edge?: Edge } | null>(null);

  const begin = (e: RPointerEvent, edge?: Edge) => {
    if (mobile || win.maximized || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag.current = { sx: e.clientX, sy: e.clientY, x: win.x, y: win.y, w: win.w, h: win.h, edge };
    focusWindow(win.id);
  };

  const move = (e: RPointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.sx;
    const dy = e.clientY - d.sy;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    if (!d.edge) {
      updateWindow(win.id, {
        x: Math.min(vw - 80, Math.max(-d.w + 80, d.x + dx)),
        y: Math.min(vh - 60, Math.max(TOPBAR_H, d.y + dy)),
      });
      return;
    }
    let { x, y, w, h } = d;
    if (d.edge.includes("e")) w = Math.max(MIN_W, d.w + dx);
    if (d.edge.includes("s")) h = Math.max(MIN_H, d.h + dy);
    if (d.edge.includes("w")) {
      w = Math.max(MIN_W, d.w - dx);
      x = d.x + (d.w - w);
    }
    if (d.edge.includes("n")) {
      h = Math.max(MIN_H, d.h - dy);
      y = Math.max(TOPBAR_H, d.y + (d.h - h));
    }
    updateWindow(win.id, { x, y, w, h });
  };

  const end = () => {
    drag.current = null;
  };

  const style = mobile
    ? { zIndex: win.z }
    : win.maximized
      ? { zIndex: win.z, left: 6, top: TOPBAR_H + 6, width: "calc(100vw - 12px)", height: `calc(100vh - ${TOPBAR_H + DOCK_SPACE}px)` }
      : { zIndex: win.z, left: win.x, top: win.y, width: win.w, height: win.h };

  return (
    <section
      className={`ae-window ${focused ? "is-focused" : ""} ${win.maximized ? "is-max" : ""} ${mobile ? "is-mobile" : ""}`}
      style={style}
      onPointerDown={() => !focused && focusWindow(win.id)}
      role="dialog"
      aria-label={win.title}
    >
      <header
        className="ae-titlebar"
        onPointerDown={(e) => begin(e)}
        onPointerMove={move}
        onPointerUp={end}
        onPointerCancel={end}
        onDoubleClick={() => !mobile && updateWindow(win.id, { maximized: !win.maximized })}
      >
        <div className="ae-title">
          <span className="ae-title-icon">{win.icon}</span>
          <span dir="auto">{win.title}</span>
        </div>
        <div className="ae-wctl" onPointerDown={(e) => e.stopPropagation()}>
          <button className="ae-wbtn" aria-label="Minimize" title="Minimize" onClick={() => updateWindow(win.id, { minimized: true })}>
            <svg viewBox="0 0 12 12" aria-hidden><path d="M2.5 6h7" /></svg>
          </button>
          {!mobile && (
            <button className="ae-wbtn" aria-label="Maximize" title={win.maximized ? "Restore" : "Maximize"} onClick={() => updateWindow(win.id, { maximized: !win.maximized })}>
              <svg viewBox="0 0 12 12" aria-hidden><path d="M6 1.8 10.2 6 6 10.2 1.8 6Z" /></svg>
            </button>
          )}
          <button className="ae-wbtn close" aria-label="Close" title="Close" onClick={() => closeWindow(win.id)}>
            <svg viewBox="0 0 12 12" aria-hidden><path d="M3 3l6 6M9 3l-6 6" /></svg>
          </button>
        </div>
      </header>
      <div className="ae-window-body">{children}</div>
      {!mobile &&
        !win.maximized &&
        EDGES.map((edge) => (
          <div
            key={edge}
            className={`ae-resize ae-resize-${edge}`}
            onPointerDown={(e) => begin(e, edge)}
            onPointerMove={move}
            onPointerUp={end}
            onPointerCancel={end}
          />
        ))}
    </section>
  );
}
