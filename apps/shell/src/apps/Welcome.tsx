import { useOS } from "../store";

const PILLARS = [
  ["Core", "Window manager, sandboxed apps, permissions"],
  ["AI", "The intent layer — say it, the OS does it"],
  ["Sync", "Your space follows you across devices"],
  ["Cloud", "State and compute that live with you"],
  ["ID", "One identity, passkeys, a key vault"],
  ["Store", "Apps, surfaces and themes"],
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
        <button className="ae-btn" onClick={() => openWindow("settings")}>Connect an AI provider</button>
      </div>
      <div className="welcome-grid">
        {PILLARS.map(([name, desc]) => (
          <div key={name} className="welcome-pill">
            <b>Aevora {name}</b>
            <span className="ae-dim">{desc}</span>
          </div>
        ))}
      </div>
      <p className="ae-dim welcome-foot">Aevora OS 0.1 “Genesis” · runs in any modern browser, on any device.</p>
    </div>
  );
}
