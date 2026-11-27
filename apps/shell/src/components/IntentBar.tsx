import { useEffect, useRef, useState } from "react";
import { providerInfo, type AgentEvent } from "@aevora/ai";
import { useOS } from "../store";
import { isMobileViewport, submitIntent } from "../system";

const SUGGESTIONS = [
  "Make it feel like a calm forest at night",
  "Plan my week as a checklist",
  "תכין לי לוח בקרה של הרגלים יומיים",
  "Timer 25 minutes for focus",
  "Open notes and terminal, then tile the windows",
  "Save this as my Work space",
];

interface LogLine {
  kind: "user" | "action" | "error" | "reply" | "info";
  text: string;
}

const TOOL_LABELS: Record<string, string> = {
  open_app: "Opened app",
  close_windows: "Closed windows",
  arrange_windows: "Arranged windows",
  set_theme: "Restyled the system",
  apply_preset: "Applied theme",
  create_surface: "Built a surface",
  create_note: "Saved a note",
  save_space: "Saved space",
  switch_space: "Switched space",
  notify: "Notified",
};

export function IntentBar() {
  const open = useOS((s) => s.intentOpen);
  const setOpen = useOS((s) => s.setIntentOpen);
  const ai = useOS((s) => s.ai);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [log, setLog] = useState<LogLine[]>([]);
  const inputRef = useRef<HTMLInputElement>(null);
  const abortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setOpen(!useOS.getState().intentOpen);
      } else if (e.key === "Escape" && useOS.getState().intentOpen) {
        setOpen(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [setOpen]);

  useEffect(() => {
    if (open) setTimeout(() => inputRef.current?.focus(), 30);
  }, [open]);

  if (!open) return null;

  const submit = async (text: string) => {
    const input = text.trim();
    if (!input || busy) return;
    setValue("");
    setBusy(true);
    setLog([{ kind: "user", text: input }]);
    const controller = new AbortController();
    abortRef.current = controller;
    const onEvent = (e: AgentEvent) => {
      if (e.type === "action") {
        setLog((l) => [...l, { kind: e.ok ? "action" : "error", text: e.ok ? `${TOOL_LABELS[e.name] ?? e.name} — ${e.summary}` : e.summary }]);
      }
    };
    try {
      const r = await submitIntent(input, onEvent, controller.signal);
      setLog((l) => [
        ...l,
        ...(r.fallbackReason ? [{ kind: "info" as const, text: `${r.fallbackReason} (answered on-device)` }] : []),
        ...(r.reply ? [{ kind: "reply" as const, text: r.reply }] : []),
      ]);
    } finally {
      setBusy(false);
      abortRef.current = null;
    }
  };

  const provider = providerInfo(ai.provider);

  return (
    <div className="ae-intent-backdrop" onPointerDown={(e) => e.target === e.currentTarget && setOpen(false)}>
      <div className="ae-intent" role="dialog" aria-label="Aevora intent bar">
        <form
          className="ae-intent-form"
          onSubmit={(e) => {
            e.preventDefault();
            void submit(value);
          }}
        >
          <span className={`ae-intent-orb ${busy ? "is-busy" : ""}`} aria-hidden>✦</span>
          <input
            ref={inputRef}
            dir="auto"
            value={value}
            onChange={(e) => setValue(e.target.value)}
            placeholder={isMobileViewport() ? "Ask Aevora…" : "What do you want to do?  ·  מה תרצה לעשות?"}
            aria-label="Intent"
            autoComplete="off"
          />
          {busy ? (
            <button type="button" className="ae-btn" onClick={() => abortRef.current?.abort()}>Stop</button>
          ) : (
            <kbd className="ae-kbd">↵</kbd>
          )}
        </form>

        {log.length > 0 ? (
          <div className="ae-intent-log">
            {log.map((l, i) => (
              <div key={i} className={`ae-log ae-log-${l.kind}`} dir="auto">
                {l.kind === "action" && <span className="ae-log-dot">●</span>}
                {l.text}
              </div>
            ))}
            {busy && <div className="ae-log ae-log-info ae-shimmer">Working…</div>}
          </div>
        ) : (
          <div className="ae-intent-suggestions">
            {SUGGESTIONS.map((s) => (
              <button key={s} className="ae-chip" dir="auto" onClick={() => void submit(s)}>{s}</button>
            ))}
          </div>
        )}

        <footer className="ae-intent-footer">
          <span>
            <span className={`ae-status-dot ${ai.provider === "local" ? "local" : ai.apiKey || !provider.needsKey ? "ok" : "warn"}`} />
            {provider.name}
            {ai.provider !== "local" && ` · ${ai.model || provider.defaultModel}`}
          </span>
          <span className="ae-dim">⌘/Ctrl K · Esc</span>
        </footer>
      </div>
    </div>
  );
}
