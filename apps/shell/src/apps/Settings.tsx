import { useEffect, useState } from "react";
import { THEME_PRESETS, type Theme } from "@aevora/core";
import { PROVIDERS, providerInfo, type Effort, type ProviderId } from "@aevora/ai";
import { useOS } from "../store";
import { AccountSettings } from "./Account";
import { deleteVaultKey, friendlyError, listVault, putVaultKey } from "../cloud/api";

type Tab = "account" | "ai" | "appearance" | "spaces" | "about";

export function SettingsApp() {
  const [tab, setTab] = useState<Tab>(() => (useOS.getState().account ? "ai" : "account"));
  return (
    <div className="app-split">
      <aside className="app-sidebar">
        {([
          ["account", "◉ Account"],
          ["ai", "✦ AI"],
          ["appearance", "🎨 Appearance"],
          ["spaces", "◐ Spaces"],
          ["about", "◆ About"],
        ] as [Tab, string][]).map(([id, label]) => (
          <button key={id} className={`side-item ${tab === id ? "is-active" : ""}`} onClick={() => setTab(id)}>
            <span className="side-title">{label}</span>
          </button>
        ))}
      </aside>
      <div className="app-main settings-main">
        {tab === "account" && <AccountSettings />}
        {tab === "ai" && <AISettings />}
        {tab === "appearance" && <AppearanceSettings />}
        {tab === "spaces" && <SpacesSettings />}
        {tab === "about" && <About />}
      </div>
    </div>
  );
}

function AISettings() {
  const ai = useOS((s) => s.ai);
  const setAI = useOS((s) => s.setAI);
  const clearHistory = useOS((s) => s.clearHistory);
  const info = providerInfo(ai.provider);
  const [showKey, setShowKey] = useState(false);

  return (
    <div className="settings-section">
      <h2>AI provider</h2>
      <p className="ae-dim">
        Apps never talk to an AI provider directly — they ask the Aevora AI service, which routes to the provider you pick here.
      </p>
      <div className="provider-grid">
        {PROVIDERS.map((p) => (
          <button
            key={p.id}
            className={`provider-card ${ai.provider === p.id ? "is-active" : ""}`}
            onClick={() =>
              ai.provider !== p.id &&
              setAI({ provider: p.id as ProviderId, model: undefined, baseUrl: undefined, apiKey: undefined, useVault: false })
            }
          >
            <b>{p.name}</b>
            <span className="ae-dim">{p.note}</span>
          </button>
        ))}
        <div className="provider-card is-disabled">
          <b>Aevora AI</b>
          <span className="ae-dim">Managed, no key needed. Coming in a later milestone.</span>
        </div>
      </div>

      {(ai.provider === "anthropic" || ai.provider === "openai") && <VaultSection provider={ai.provider} />}

      {ai.provider !== "local" && (
        <div className="form-grid">
          {info.needsKey && !ai.useVault && (
            <label>
              <span>API key</span>
              <div className="input-row">
                <input
                  type={showKey ? "text" : "password"}
                  value={ai.apiKey ?? ""}
                  placeholder={info.keyHint}
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(e) => setAI({ apiKey: e.target.value.trim() || undefined })}
                />
                <button className="ae-btn" onClick={() => setShowKey((v) => !v)}>{showKey ? "Hide" : "Show"}</button>
              </div>
              <small className="ae-dim">Stored only in this browser and sent only to {info.name}.</small>
            </label>
          )}
          <label>
            <span>Model</span>
            <input value={ai.model ?? ""} placeholder={info.defaultModel} onChange={(e) => setAI({ model: e.target.value.trim() || undefined })} />
          </label>
          {info.defaultBaseUrl && (
            <label>
              <span>Endpoint</span>
              <input value={ai.baseUrl ?? ""} placeholder={info.defaultBaseUrl} onChange={(e) => setAI({ baseUrl: e.target.value.trim() || undefined })} />
            </label>
          )}
          {ai.provider === "anthropic" && (
            <label>
              <span>Effort</span>
              <select value={ai.effort ?? "low"} onChange={(e) => setAI({ effort: e.target.value as Effort })}>
                <option value="low">Low — fastest, good for commands</option>
                <option value="medium">Medium</option>
                <option value="high">High — deeper reasoning, slower</option>
              </select>
            </label>
          )}
        </div>
      )}
      <button className="ae-btn" onClick={clearHistory}>Clear conversation memory</button>
    </div>
  );
}

function VaultSection({ provider }: { provider: "anthropic" | "openai" }) {
  const account = useOS((s) => s.account);
  const ai = useOS((s) => s.ai);
  const setAI = useOS((s) => s.setAI);
  const [hint, setHint] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!account) return;
    setHint(null);
    listVault()
      .then((r) => setHint(r.keys.find((k) => k.provider === provider)?.hint ?? null))
      .catch((err) => setError(friendlyError(err)));
  }, [account, provider]);

  if (!account) {
    return (
      <p className="notice">
        Sign in to Aevora ID (Settings → Account) to keep this key in your encrypted vault instead of this browser. Then it works on all your devices.
      </p>
    );
  }

  const moveToVault = async () => {
    if (!ai.apiKey) return;
    setBusy(true);
    setError(null);
    try {
      const r = await putVaultKey(provider, ai.apiKey);
      setHint(r.hint);
      setAI({ apiKey: undefined, useVault: true });
    } catch (err) {
      setError(friendlyError(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="vault-card">
      <div>
        <b>🔐 Aevora ID vault</b>
        <div className="ae-dim">
          {hint
            ? `Your ${provider === "anthropic" ? "Anthropic" : "OpenAI"} key (${hint}) is stored encrypted on Aevora Cloud and never sent back to any device.`
            : "Store your key encrypted on Aevora Cloud. Requests go through your cloud, so the key never lives in a browser."}
        </div>
      </div>
      <div className="vault-actions">
        {hint ? (
          <>
            <label className="check">
              <input type="checkbox" checked={!!ai.useVault} onChange={(e) => setAI({ useVault: e.target.checked })} />
              <span>Use the vault key on all my devices</span>
            </label>
            <button
              className="ae-btn danger"
              onClick={async () => {
                await deleteVaultKey(provider).catch(() => undefined);
                setHint(null);
                setAI({ useVault: false });
              }}
            >
              Remove from vault
            </button>
          </>
        ) : (
          <button className="ae-btn primary" disabled={!ai.apiKey || busy} onClick={() => void moveToVault()}>
            {ai.apiKey ? "Move key to vault" : "Enter a key below first"}
          </button>
        )}
      </div>
      {error && <p className="notice error">{error}</p>}
    </div>
  );
}

function AppearanceSettings() {
  const theme = useOS((s) => s.theme);
  const setTheme = useOS((s) => s.setTheme);
  const applyPreset = useOS((s) => s.applyPreset);
  const set = (patch: Partial<Theme>) => setTheme(patch);

  return (
    <div className="settings-section">
      <h2>Appearance</h2>
      <p className="ae-dim">Or just ask: “make it warmer”, “תעשה את זה כהה עם סגול”.</p>
      <div className="preset-grid">
        {THEME_PRESETS.map((p) => (
          <button key={p.name} className={`preset ${theme.name === p.name ? "is-active" : ""}`} onClick={() => applyPreset(p.name)}>
            <span className="preset-swatch" style={{ background: `linear-gradient(135deg, ${p.wallpaper.join(", ")})` }}>
              <span style={{ background: p.accent }} />
            </span>
            {p.name}
          </button>
        ))}
      </div>
      <div className="form-grid">
        <label>
          <span>Mode</span>
          <select value={theme.mode} onChange={(e) => set({ mode: e.target.value as Theme["mode"] })}>
            <option value="dark">Dark</option>
            <option value="light">Light</option>
          </select>
        </label>
        <label>
          <span>Accent</span>
          <input type="color" value={theme.accent} onChange={(e) => set({ accent: e.target.value })} />
        </label>
        <label>
          <span>Wallpaper style</span>
          <select value={theme.wallpaperStyle} onChange={(e) => set({ wallpaperStyle: e.target.value as Theme["wallpaperStyle"] })}>
            {["aurora", "mesh", "linear", "radial", "solid"].map((s) => <option key={s} value={s}>{s}</option>)}
          </select>
        </label>
        <label>
          <span>Font</span>
          <select value={theme.font} onChange={(e) => set({ font: e.target.value as Theme["font"] })}>
            {["system", "rounded", "mono", "serif"].map((s) => <option key={s} value={s}>{s}</option>)}
          </select>
        </label>
        <label>
          <span>Glass ({Math.round(theme.glass * 100)}%)</span>
          <input type="range" min={0.3} max={1} step={0.02} value={theme.glass} onChange={(e) => set({ glass: Number(e.target.value) })} />
        </label>
        <label>
          <span>Corners ({theme.radius}px)</span>
          <input type="range" min={0} max={28} value={theme.radius} onChange={(e) => set({ radius: Number(e.target.value) })} />
        </label>
        <label className="check">
          <input type="checkbox" checked={theme.motion} onChange={(e) => set({ motion: e.target.checked })} />
          <span>Animated wallpaper</span>
        </label>
      </div>
    </div>
  );
}

function SpacesSettings() {
  const spaces = useOS((s) => s.spaces);
  const active = useOS((s) => s.activeSpace);
  const saveSpace = useOS((s) => s.saveSpace);
  const switchSpace = useOS((s) => s.switchSpace);
  const deleteSpace = useOS((s) => s.deleteSpace);
  const [name, setName] = useState("");

  return (
    <div className="settings-section">
      <h2>Spaces</h2>
      <p className="ae-dim">A space remembers a look and a set of windows — Morning, Work, Evening. Switch in one tap, or ask Aevora.</p>
      <form
        className="input-row"
        onSubmit={(e) => {
          e.preventDefault();
          if (name.trim()) { saveSpace(name.trim()); setName(""); }
        }}
      >
        <input dir="auto" value={name} placeholder="Name this space…" onChange={(e) => setName(e.target.value)} />
        <button className="ae-btn primary" type="submit">Save current</button>
      </form>
      <div className="space-list">
        {spaces.map((sp) => (
          <div key={sp.name} className={`space-row ${sp.name === active ? "is-active" : ""}`}>
            <span className="preset-swatch small" style={{ background: `linear-gradient(135deg, ${sp.theme.wallpaper.join(", ")})` }} />
            <b dir="auto">{sp.name}</b>
            <span className="ae-dim">{sp.windows.length} windows · {sp.theme.name}</span>
            <div className="ae-topbar-spacer" />
            <button className="ae-btn" onClick={() => switchSpace(sp.name)}>Switch</button>
            <button className="ae-btn danger" onClick={() => deleteSpace(sp.name)}>Delete</button>
          </div>
        ))}
        {spaces.length === 0 && <div className="ae-dim">No spaces yet.</div>}
      </div>
    </div>
  );
}

function About() {
  const trusted = useOS((s) => s.trustedStoreKey);
  const setTrusted = useOS((s) => s.setTrustedStoreKey);
  return (
    <div className="settings-section">
      <h2>Aevora OS 0.3 “Ecosystem”</h2>
      <p>Milestone 3: the Aevora Store and app SDK, on top of ID, Cloud, Sync and the Core + OS shell. Runs in any modern browser, on desktop, tablet or phone.</p>
      <ul className="about-list">
        <li><b>Core</b> — theme engine, generative-UI surfaces, system actions, virtual file system</li>
        <li><b>AI</b> — provider-neutral intent layer: on-device, Anthropic, OpenAI, Ollama</li>
        <li><b>ID, Cloud, Sync</b> — passkeys, device linking, encrypted key vault, live sync that works offline</li>
        <li><b>Store + SDK</b> — sandboxed apps, permissions you control, signed packages, publishing</li>
        <li><b>Next</b> — managed Aevora AI and the Rust kernel</li>
      </ul>
      <div className="settings-subhead">Aevora Store trust</div>
      <p className="ae-dim">
        {trusted
          ? `This device trusts Store packages signed by key …${trusted.slice(-8)}. If the Store's key was changed on purpose, trust the new one.`
          : "This device will trust the Store's signing key the first time it installs an app."}
      </p>
      {trusted && (
        <button className="ae-btn" onClick={() => setTrusted(null)}>Trust the Store's current key</button>
      )}
      <button
        className="ae-btn danger"
        onClick={() => {
          if (confirm("Reset Aevora? This erases your files, spaces and settings on this device.")) {
            try { localStorage.removeItem("aevora-os"); } catch { /* storage unavailable */ }
            location.reload();
          }
        }}
      >
        Reset this device
      </button>
    </div>
  );
}
