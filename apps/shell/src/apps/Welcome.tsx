import { useOS } from "../store";

const PILLARS = [
  ["Core", "Window manager, sandboxed apps, permissions"],
  ["AI", "The intent layer — say it, the OS does it"],
  ["ID", "Passkeys, device linking, an encrypted key vault"],
  ["Sync", "Files, look and spaces follow you, even offline"],
  ["Cloud", "Your own server: one command with Docker"],
  ["Store", "Sandboxed apps with clear permissions"],
  ["Workspace", "Files, docs and a terminal anywhere"],
  ["Kernel", "A Rust microkernel (in planning)"],
];

export function WelcomeApp() {
  const setIntentOpen = useOS((s) => s.setIntentOpen);
  const openWindow = useOS((s) => s.openWindow);
  return (
    <div className="app-welcome">
      <div className="welcome-hero">
        <div className="welcome-mark">◆</div>
        <h1>Aevora</h1>
        <p className="ae-dim">An operating system that forms around you.</p>
      </div>
      <p>
        There's no start menu. Press <kbd className="ae-kbd">⌘/Ctrl K</kbd> or tap <b>Ask Aevora</b> and say what you want —
        open things, restyle the whole system, or have it build a live surface for you.
      </p>
      <div className="welcome-actions">
        <button className="ae-btn primary" onClick={() => setIntentOpen(true)}>✦ Try the intent bar</button>
        <button className="ae-btn" onClick={() => openWindow("settings")}>Sign in to sync your devices</button>
      </div>
      <div className="welcome-grid">
        {PILLARS.map(([name, desc]) => (
          <div key={name} className="welcome-pill">
            <b>Aevora {name}</b>
            <span className="ae-dim">{desc}</span>
          </div>
        ))}
      </div>
      <p className="ae-dim welcome-foot">Aevora OS 0.4 “Intelligence” · runs in any modern browser, on any device.</p>
    </div>
  );
}
