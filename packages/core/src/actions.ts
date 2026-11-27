import type { SystemAction } from "./system.js";
import { isAppId, isInstalledAppId } from "./system.js";
import { sanitizeTheme, DEFAULT_THEME, type Theme } from "./theme.js";
import { sanitizeWidget } from "./widget.js";

export type ParseResult = { ok: true; action: SystemAction } | { ok: false; error: string };

const text = (v: unknown, max = 200) => (typeof v === "string" && v.trim() ? v.trim().slice(0, max) : null);

/**
 * Turn an untrusted tool call (name + JSON input from any AI provider) into a
 * validated SystemAction. This is the security boundary between the model and
 * the OS: nothing reaches the shell without passing through here.
 */
export function parseToolCall(name: string, input: unknown): ParseResult {
  const i = (input && typeof input === "object" ? input : {}) as Record<string, unknown>;
  switch (name) {
    case "open_app":
      return isAppId(i.app) || isInstalledAppId(i.app)
        ? { ok: true, action: { kind: "open_app", app: i.app } }
        : fail(`Unknown app: ${String(i.app)}`);
    case "open_store": {
      const query = text(i.query, 60);
      return { ok: true, action: query ? { kind: "open_store", query } : { kind: "open_store" } };
    }
    case "close_windows": {
      const t = i.target;
      if (t === "all" || t === "focused" || isAppId(t)) return { ok: true, action: { kind: "close_windows", target: t } };
      return fail("target must be 'all', 'focused' or an app id");
    }
    case "arrange_windows":
      return i.layout === "tile" || i.layout === "cascade"
        ? { ok: true, action: { kind: "arrange_windows", layout: i.layout } }
        : fail("layout must be 'tile' or 'cascade'");
    case "set_theme": {
      // Keep only fields that survive sanitization against a base, so the shell
      // merges exactly what the model asked to change.
      const clean = sanitizeTheme(i, DEFAULT_THEME);
      const patch: Partial<Theme> = {};
      for (const key of Object.keys(i) as (keyof Theme)[]) {
        if (key in clean) (patch as Record<string, unknown>)[key] = clean[key];
      }
      return Object.keys(patch).length ? { ok: true, action: { kind: "set_theme", patch } } : fail("No valid theme fields");
    }
    case "apply_preset": {
      const n = text(i.name, 40);
      return n ? { ok: true, action: { kind: "apply_preset", name: n } } : fail("name is required");
    }
    case "create_surface": {
      const spec = sanitizeWidget(i);
      return spec ? { ok: true, action: { kind: "create_surface", spec } } : fail("Surface needs a title and at least one valid block");
    }
    case "create_note": {
      const title = text(i.title, 120);
      const body = typeof i.body === "string" ? i.body.slice(0, 20000) : "";
      return title ? { ok: true, action: { kind: "create_note", title, body } } : fail("title is required");
    }
    case "save_space":
    case "switch_space": {
      const n = text(i.name, 40);
      return n ? { ok: true, action: { kind: name, name: n } } : fail("name is required");
    }
    case "notify": {
      const m = text(i.message, 300);
      return m ? { ok: true, action: { kind: "notify", message: m } } : fail("message is required");
    }
    default:
      return fail(`Unknown tool: ${name}`);
  }
}

const fail = (error: string): ParseResult => ({ ok: false, error });
