import { useEffect, useState } from "react";
import type { WidgetBlock, WidgetSpec } from "@aevora/core";
import { submitIntent } from "../system";
import { useOS } from "../store";

/** Renders an AI-generated surface from the safe block vocabulary. */
export function Surface({ spec }: { spec: WidgetSpec }) {
  return (
    <div className="ae-surface" dir="auto">
      {spec.blocks.map((b, i) => (
        <Block key={i} block={b} />
      ))}
    </div>
  );
}

function Block({ block }: { block: WidgetBlock }) {
  switch (block.type) {
    case "heading":
      return <h2 className="sf-heading">{block.text}</h2>;
    case "text":
      return <p className="sf-text">{block.text}</p>;
    case "stat":
      return (
        <div className="sf-stats"><Stat {...block} /></div>
      );
    case "stats":
      return (
        <div className="sf-stats">{block.items.map((s, i) => <Stat key={i} {...s} />)}</div>
      );
    case "list":
      return <ul className="sf-list">{block.items.map((t, i) => <li key={i}>{t}</li>)}</ul>;
    case "checklist":
      return <Checklist items={block.items} />;
    case "kv":
      return (
        <dl className="sf-kv">
          {block.rows.map((r, i) => (
            <div key={i}><dt>{r.key}</dt><dd>{r.value}</dd></div>
          ))}
        </dl>
      );
    case "bar_chart":
      return <BarChart data={block.data} unit={block.unit} />;
    case "progress":
      return (
        <div className="sf-progress">
          <div className="sf-progress-label"><span>{block.label}</span><span>{Math.round(block.value)}%</span></div>
          <div className="sf-progress-track"><div style={{ width: `${block.value}%` }} /></div>
        </div>
      );
    case "quote":
      return (
        <blockquote className="sf-quote">
          “{block.text}”{block.author && <cite>— {block.author}</cite>}
        </blockquote>
      );
    case "button":
      return <IntentButton label={block.label} intent={block.intent} />;
    case "timer":
      return <Timer seconds={block.seconds} label={block.label} />;
    case "clock":
      return <Clock timezone={block.timezone} label={block.label} />;
    case "divider":
      return <hr className="sf-divider" />;
  }
}

function Stat({ label, value, delta }: { label: string; value: string; delta?: string }) {
  const negative = delta?.trim().startsWith("-");
  return (
    <div className="sf-stat">
      <div className="sf-stat-label">{label}</div>
      <div className="sf-stat-value">{value}</div>
      {delta && <div className={`sf-stat-delta ${negative ? "neg" : "pos"}`}>{delta}</div>}
    </div>
  );
}

function Checklist({ items }: { items: { text: string; done: boolean }[] }) {
  const [state, setState] = useState(items.map((i) => i.done));
  const done = state.filter(Boolean).length;
  return (
    <div className="sf-checklist">
      <div className="sf-check-count">{done}/{items.length}</div>
      {items.map((item, i) => (
        <label key={i} className={state[i] ? "is-done" : ""}>
          <input
            type="checkbox"
            checked={state[i] ?? false}
            onChange={() => setState((s) => s.map((v, j) => (j === i ? !v : v)))}
          />
          <span>{item.text}</span>
        </label>
      ))}
    </div>
  );
}

function BarChart({ data, unit }: { data: { label: string; value: number }[]; unit?: string }) {
  const max = Math.max(...data.map((d) => Math.abs(d.value)), 1);
  return (
    <div className="sf-bars" role="img" aria-label="Bar chart">
      {data.map((d, i) => (
        <div className="sf-bar" key={i} title={`${d.label}: ${d.value}${unit ?? ""}`}>
          <div className="sf-bar-value">{d.value.toLocaleString()}{unit}</div>
          <div className="sf-bar-track"><div style={{ height: `${(Math.abs(d.value) / max) * 100}%` }} /></div>
          <div className="sf-bar-label">{d.label}</div>
        </div>
      ))}
    </div>
  );
}

function IntentButton({ label, intent }: { label: string; intent: string }) {
  const [busy, setBusy] = useState(false);
  const notify = useOS((s) => s.notify);
  return (
    <button
      className="ae-btn primary sf-button"
      disabled={busy}
      onClick={async () => {
        setBusy(true);
        try {
          const r = await submitIntent(intent);
          if (r.reply) notify(r.reply);
        } finally {
          setBusy(false);
        }
      }}
    >
      {busy ? "…" : label}
    </button>
  );
}

const fmt = (s: number) => {
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h ? `${h}:${pad(m)}:${pad(sec)}` : `${pad(m)}:${pad(sec)}`;
};

function Timer({ seconds, label }: { seconds: number; label?: string }) {
  const [left, setLeft] = useState(seconds);
  const [running, setRunning] = useState(true);
  const notify = useOS((s) => s.notify);

  useEffect(() => {
    if (!running || left <= 0) return;
    const t = setTimeout(() => setLeft((l) => l - 1), 1000);
    return () => clearTimeout(t);
  }, [running, left]);

  useEffect(() => {
    if (left === 0) notify(`⏰ ${label ?? "Timer"} — time's up`);
  }, [left, label, notify]);

  const pct = ((seconds - left) / seconds) * 100;
  return (
    <div className="sf-timer">
      <div className="sf-timer-ring" style={{ ["--pct" as string]: `${pct}%` }}>
        <span>{fmt(Math.max(0, left))}</span>
      </div>
      <div className="sf-timer-controls">
        <button className="ae-btn" onClick={() => setRunning((r) => !r)} disabled={left <= 0}>
          {running ? "Pause" : "Resume"}
        </button>
        <button className="ae-btn" onClick={() => { setLeft(seconds); setRunning(true); }}>Reset</button>
      </div>
    </div>
  );
}

function Clock({ timezone, label }: { timezone?: string; label?: string }) {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const t = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(t);
  }, []);
  const time = now.toLocaleTimeString([], { timeZone: timezone, hour: "2-digit", minute: "2-digit", second: "2-digit" });
  const date = now.toLocaleDateString([], { timeZone: timezone, weekday: "long", day: "numeric", month: "long" });
  return (
    <div className="sf-clock">
      <div className="sf-clock-time">{time}</div>
      <div className="sf-clock-date">{label ?? timezone ?? date}</div>
      {(label || timezone) && <div className="sf-clock-date">{date}</div>}
    </div>
  );
}
