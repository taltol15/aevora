/**
 * Generative UI: the AI composes "surfaces" out of a small, safe vocabulary of
 * blocks instead of writing HTML. The shell renders them natively, so a
 * generated surface looks like the rest of the OS and can never run code.
 */

export type WidgetBlock =
  | { type: "heading"; text: string }
  | { type: "text"; text: string }
  | { type: "stat"; label: string; value: string; delta?: string }
  | { type: "stats"; items: { label: string; value: string; delta?: string }[] }
  | { type: "list"; items: string[] }
  | { type: "checklist"; items: { text: string; done: boolean }[] }
  | { type: "kv"; rows: { key: string; value: string }[] }
  | { type: "bar_chart"; data: { label: string; value: number }[]; unit?: string }
  | { type: "progress"; label: string; value: number }
  | { type: "quote"; text: string; author?: string }
  | { type: "button"; label: string; intent: string }
  | { type: "timer"; seconds: number; label?: string }
  | { type: "clock"; timezone?: string; label?: string }
  | { type: "divider" };

export interface WidgetSpec {
  title: string;
  icon?: string;
  blocks: WidgetBlock[];
}

const MAX_BLOCKS = 40;
const MAX_ITEMS = 50;

const str = (v: unknown, max = 2000): string | null =>
  typeof v === "string" ? v.slice(0, max) : typeof v === "number" ? String(v) : null;
const num = (v: unknown): number | null => {
  const n = typeof v === "string" ? Number(v) : v;
  return typeof n === "number" && Number.isFinite(n) ? n : null;
};
const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v.slice(0, MAX_ITEMS) : []);
const obj = (v: unknown): Record<string, unknown> =>
  v && typeof v === "object" ? (v as Record<string, unknown>) : {};

function isValidTimezone(tz: string): boolean {
  try {
    new Intl.DateTimeFormat("en", { timeZone: tz });
    return true;
  } catch {
    return false;
  }
}

function sanitizeBlock(raw: unknown): WidgetBlock | null {
  const b = obj(raw);
  switch (b.type) {
    case "heading":
    case "text": {
      const text = str(b.text);
      return text === null ? null : { type: b.type, text };
    }
    case "stat": {
      const label = str(b.label, 80);
      const value = str(b.value, 80);
      if (label === null || value === null) return null;
      const delta = str(b.delta, 40);
      return delta ? { type: "stat", label, value, delta } : { type: "stat", label, value };
    }
    case "stats": {
      const items = arr(b.items)
        .map((i) => {
          const o = obj(i);
          const label = str(o.label, 80);
          const value = str(o.value, 80);
          const delta = str(o.delta, 40);
          return label !== null && value !== null ? { label, value, ...(delta ? { delta } : {}) } : null;
        })
        .filter((i): i is { label: string; value: string; delta?: string } => i !== null)
        .slice(0, 6);
      return items.length ? { type: "stats", items } : null;
    }
    case "list": {
      const items = arr(b.items).map((i) => str(i, 500)).filter((i): i is string => i !== null);
      return items.length ? { type: "list", items } : null;
    }
    case "checklist": {
      const items = arr(b.items)
        .map((i) => {
          if (typeof i === "string") return { text: i.slice(0, 500), done: false };
          const o = obj(i);
          const text = str(o.text, 500);
          return text === null ? null : { text, done: o.done === true };
        })
        .filter((i): i is { text: string; done: boolean } => i !== null);
      return items.length ? { type: "checklist", items } : null;
    }
    case "kv": {
      const rows = arr(b.rows)
        .map((r) => {
          const o = obj(r);
          const key = str(o.key, 120);
          const value = str(o.value, 500);
          return key !== null && value !== null ? { key, value } : null;
        })
        .filter((r): r is { key: string; value: string } => r !== null);
      return rows.length ? { type: "kv", rows } : null;
    }
    case "bar_chart": {
      const data = arr(b.data)
        .map((d) => {
          const o = obj(d);
          const label = str(o.label, 40);
          const value = num(o.value);
          return label !== null && value !== null ? { label, value } : null;
        })
        .filter((d): d is { label: string; value: number } => d !== null)
        .slice(0, 24);
      if (!data.length) return null;
      const unit = str(b.unit, 12);
      return unit ? { type: "bar_chart", data, unit } : { type: "bar_chart", data };
    }
    case "progress": {
      const label = str(b.label, 120);
      const value = num(b.value);
      return label === null || value === null
        ? null
        : { type: "progress", label, value: Math.min(100, Math.max(0, value)) };
    }
    case "quote": {
      const text = str(b.text, 1000);
      if (text === null) return null;
      const author = str(b.author, 120);
      return author ? { type: "quote", text, author } : { type: "quote", text };
    }
    case "button": {
      const label = str(b.label, 60);
      const intent = str(b.intent, 500);
      return label && intent ? { type: "button", label, intent } : null;
    }
    case "timer": {
      const seconds = num(b.seconds);
      if (seconds === null || seconds <= 0) return null;
      const label = str(b.label, 80);
      const block: WidgetBlock = { type: "timer", seconds: Math.min(86400, Math.round(seconds)) };
      return label ? { ...block, label } : block;
    }
    case "clock": {
      const tz = str(b.timezone, 64);
      const label = str(b.label, 80);
      return {
        type: "clock",
        ...(tz && isValidTimezone(tz) ? { timezone: tz } : {}),
        ...(label ? { label } : {}),
      };
    }
    case "divider":
      return { type: "divider" };
    default:
      return null;
  }
}

/** Validate an untrusted widget spec (e.g. from an AI tool call). */
export function sanitizeWidget(raw: unknown): WidgetSpec | null {
  const o = obj(raw);
  const title = str(o.title, 80)?.trim();
  const blocks = arr(o.blocks)
    .slice(0, MAX_BLOCKS)
    .map(sanitizeBlock)
    .filter((b): b is WidgetBlock => b !== null);
  if (!title || blocks.length === 0) return null;
  const icon = str(o.icon, 8)?.trim();
  return icon ? { title, icon, blocks } : { title, blocks };
}

/** JSON schema shared by every AI provider for the `create_surface` tool. */
export const WIDGET_BLOCK_SCHEMA = {
  type: "object",
  description:
    "One UI block. Fields used depend on `type`: heading/text{text}; stat{label,value,delta?}; " +
    "stats{items:[{label,value,delta?}]}; list{items:[string]}; checklist{items:[{text,done}]}; " +
    "kv{rows:[{key,value}]}; bar_chart{data:[{label,value:number}],unit?}; progress{label,value:0-100}; " +
    "quote{text,author?}; button{label,intent} (clicking runs `intent` as a new request to Aevora); " +
    "timer{seconds,label?}; clock{timezone? (IANA), label?}; divider{}.",
  properties: {
    type: {
      type: "string",
      enum: [
        "heading", "text", "stat", "stats", "list", "checklist", "kv",
        "bar_chart", "progress", "quote", "button", "timer", "clock", "divider",
      ],
    },
  },
  required: ["type"],
} as const;
