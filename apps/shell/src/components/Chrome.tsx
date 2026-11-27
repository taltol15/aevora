import { useEffect, useState } from "react";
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
      {surfaces.length > 0 && <div className="ae-dock-sep" />}
      {surfaces.slice(-4).map((w) => (
        <DockItem key={w.id} icon={w.icon} label={w.title} running onClick={() => focusWindow(w.id)} />
      ))}
    </nav>
  );
}

function DockItem({ icon, label, running, onClick }: { icon: string; label: string; running: boolean; onClick: () => void }) {
  return (
    <button className="ae-dock-item" onClick={onClick} aria-label={label} data-label={label}>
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
