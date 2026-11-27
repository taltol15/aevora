import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { BUILTIN_APPS } from "@aevora/core";
import { providerInfo } from "@aevora/ai";
import { useOS } from "../store";
import { SYNC_LABELS } from "../apps/Account";

const isApple = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
export const SHORTCUT = isApple ? "⌘K" : "Ctrl K";

export function TopBar() {
  const [now, setNow] = useState(() => new Date());
  const focused = useOS((s) => s.windows.find((w) => w.id === s.focusedId && !w.minimized));
  const activeSpace = useOS((s) => s.activeSpace);
  const ai = useOS((s) => s.ai);
  const setIntentOpen = useOS((s) => s.setIntentOpen);
  const openWindow = useOS((s) => s.openWindow);

  useEffect(() => {
    const t = setInterval(() => setNow(new Date()), 15000);
    return () => clearInterval(t);
  }, []);

  const syncStatus = useOS((s) => s.syncStatus);
  const account = useOS((s) => s.account);

  return (
    <div className="ae-topbar">
      <div className="ae-island">
        <button className="ae-topbar-logo" onClick={() => openWindow("welcome")} aria-label="About Aevora">
          <span className="ae-logo-mark">◆</span> Aevora
        </button>
        {focused && <span className="ae-topbar-app" dir="auto">{focused.title}</span>}
      </div>
      <div className="ae-topbar-spacer" />
      <div className="ae-island">
        {activeSpace && <span className="ae-topbar-pill" title="Active space">◐ {activeSpace}</span>}
        <button
          className={`ae-topbar-pill sync-${syncStatus}`}
          onClick={() => openWindow("settings")}
          title={account ? `Aevora ID: ${account.user.name}. ${SYNC_LABELS[syncStatus]}` : "Sign in to sync your devices"}
        >
          <span className="sync-dot" /> {account ? account.user.name : "Sign in"}
        </button>
        <button className="ae-topbar-pill ae-hide-mobile" onClick={() => openWindow("settings")} title="AI provider">
          ✦ {ai.provider === "local" ? "On-device" : providerInfo(ai.provider).name.split(" ")[0]}
        </button>
        <button className="ae-topbar-pill ae-hide-mobile" onClick={() => setIntentOpen(true)}>{SHORTCUT}</button>
        <span className="ae-topbar-clock">
          {now.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" })}{" "}
          {now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
        </span>
      </div>
    </div>
  );
}

export function Dock({ mobile }: { mobile: boolean }) {
  const windows = useOS((s) => s.windows);
  const focusedId = useOS((s) => s.focusedId);
  const openWindow = useOS((s) => s.openWindow);
  const focusWindow = useOS((s) => s.focusWindow);
  const updateWindow = useOS((s) => s.updateWindow);
  const setIntentOpen = useOS((s) => s.setIntentOpen);
  const surfaces = windows.filter((w) => w.app === "surface");
  const [launcher, setLauncher] = useState(false);
  const installed = useOS((s) => s.installed);
  const installedApps = Object.values(installed).sort((a, b) => a.installedAt - b.installedAt).slice(0, 8);

  const launch = (app: (typeof BUILTIN_APPS)[number]["id"]) => {
    const running = windows.filter((w) => w.app === app);
    const top = [...running].sort((a, b) => b.z - a.z)[0];
    if (top && top.id === focusedId && !top.minimized && !mobile) updateWindow(top.id, { minimized: true });
    else if (top) focusWindow(top.id);
    else openWindow(app);
  };

  const apps = BUILTIN_APPS.filter((a) => a.id !== "welcome");
  const half = Math.ceil(apps.length / 2);

  return (
    <nav className="ae-dock" aria-label="Dock">
      {apps.slice(0, half).map((a) => (
        <DockItem key={a.id} icon={a.icon} label={a.name} running={windows.some((w) => w.app === a.id)} onClick={() => launch(a.id)} />
      ))}
      <button className="ae-dock-ask" onClick={() => setIntentOpen(true)} aria-label="Ask Aevora">
        <span>✦</span>
        <span className="ae-dock-ask-label">Ask Aevora</span>
      </button>
      {apps.slice(half).map((a) => (
        <DockItem key={a.id} icon={a.icon} label={a.name} running={windows.some((w) => w.app === a.id)} onClick={() => launch(a.id)} />
      ))}
      {installedApps.length > 0 && <div className="ae-dock-sep ae-dock-extra" />}
      {installedApps.map((a) => (
        <DockItem
          extra
          key={a.manifest.id}
          icon={a.manifest.icon}
          label={a.manifest.name}
          running={windows.some((w) => w.app === "app" && w.arg === a.manifest.id)}
          onClick={() => {
            const w = windows.find((x) => x.app === "app" && x.arg === a.manifest.id);
            if (w) focusWindow(w.id);
            else openWindow("app", { arg: a.manifest.id });
          }}
        />
      ))}
      {surfaces.length > 0 && <div className="ae-dock-sep ae-dock-extra" />}
      {surfaces.slice(-4).map((w) => (
        <DockItem key={w.id} icon={w.icon} label={w.title} running onClick={() => focusWindow(w.id)} extra />
      ))}
      <button className="ae-dock-item ae-dock-apps" aria-label="All apps" data-label="All apps" onClick={() => setLauncher(true)}>
        <span className="ae-dock-icon">⊞</span>
      </button>
      {launcher && createPortal(<Launcher onClose={() => setLauncher(false)} />, document.body)}
    </nav>
  );
}

/** Every app in one grid, built-in and installed. The way to reach apps on a phone. */
function Launcher({ onClose }: { onClose: () => void }) {
  const installed = useOS((s) => s.installed);
  const openWindow = useOS((s) => s.openWindow);
  const [q, setQ] = useState("");
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  const items = [
    ...BUILTIN_APPS.map((a) => ({ key: a.id, name: a.name, icon: a.icon, open: () => openWindow(a.id) })),
    ...Object.values(installed)
      .sort((a, b) => a.manifest.name.localeCompare(b.manifest.name))
      .map((a) => ({ key: a.manifest.id, name: a.manifest.name, icon: a.manifest.icon, open: () => openWindow("app", { arg: a.manifest.id }) })),
  ].filter((i) => !q.trim() || i.name.toLowerCase().includes(q.trim().toLowerCase()));
  return (
    <div className="ae-launcher" role="dialog" aria-label="All apps" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="ae-launcher-inner">
        <input id="launcher-search" dir="auto" autoFocus value={q} placeholder="Find an app…" onChange={(e) => setQ(e.target.value)} />
        <div className="ae-launcher-grid">
          {items.map((i) => (
            <button key={i.key} className="ae-launcher-item" onClick={() => { i.open(); onClose(); }}>
              <span className="store-icon big">{i.icon}</span>
              <span dir="auto">{i.name}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

function DockItem({ icon, label, running, onClick, extra }: { icon: string; label: string; running: boolean; onClick: () => void; extra?: boolean }) {
  return (
    <button className={`ae-dock-item ${extra ? "ae-dock-extra" : ""}`} onClick={onClick} aria-label={label} data-label={label}>
      <span className="ae-dock-icon">{icon}</span>
      {running && <span className="ae-dock-dot" />}
    </button>
  );
}

export function Toasts() {
  const toasts = useOS((s) => s.toasts);
  const dismiss = useOS((s) => s.dismissToast);
  return (
    <div className="ae-toasts" aria-live="polite">
      {toasts.map((t) => (
        <button key={t.id} className="ae-toast" dir="auto" onClick={() => dismiss(t.id)}>{t.message}</button>
      ))}
    </div>
  );
}
