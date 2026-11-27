/**
 * Offline intent engine. Handles common requests (English + Hebrew) with no
 * network and no AI provider, so Aevora is useful from the first boot. When a
 * cloud or local model is configured, it handles everything this can't.
 */
import type { SystemAction } from "./system.js";
import { THEME_PRESETS } from "./theme.js";

export interface LocalIntentResult {
  actions: SystemAction[];
  reply: string;
  /** False when the engine didn't understand and a model should take over. */
  understood: boolean;
}

const APP_WORDS: [RegExp, string][] = [
  [/\b(notes?|notepad)\b|פתק(ים)?|רשימות/i, "notes"],
  [/\b(files?|finder|explorer)\b|קבצים|קובץ/i, "files"],
  [/\b(terminal|shell|console)\b|טרמינל|מסוף/i, "terminal"],
  [/\b(settings|preferences|config)\b|הגדרות/i, "settings"],
  [/\b(welcome|about|intro)\b|ברוכים|אודות/i, "welcome"],
  [/\b(store|app ?store|apps)\b|חנות|אפליקציות/i, "store"],
];

const PRESET_WORDS: [RegExp, string][] = [
  [/\bforest\b|יער/i, "Forest"],
  [/\bsunset\b|שקיעה/i, "Sunset"],
  [/\bpaper\b|נייר/i, "Paper"],
  [/\baurora\b|זוהר/i, "Aurora"],
  [/\b(hacker|matrix)\b|האקר/i, "Terminal"],
];

const COLOR_WORDS: [RegExp, string][] = [
  [/\bred\b|אדום/i, "#e5484d"],
  [/\bgreen\b|ירוק/i, "#46a758"],
  [/\bblue\b|כחול/i, "#3e63dd"],
  [/\bpurple\b|סגול/i, "#8e4ec6"],
  [/\bpink\b|ורוד/i, "#d6409f"],
  [/\borange\b|כתום/i, "#f76b15"],
  [/\byellow\b|צהוב/i, "#f5d90a"],
  [/\b(teal|cyan)\b|טורקיז/i, "#12a594"],
  [/\bgold\b|זהב/i, "#ffb347"],
];

const has = (s: string, re: RegExp) => re.test(s);
const isHebrew = (s: string) => /[֐-׿]/.test(s);

export function parseLocalIntent(input: string, installed: { id: string; name: string }[] = []): LocalIntentResult {
  const s = input.trim();
  const he = isHebrew(s);
  const t = (en: string, hebrew: string) => (he ? hebrew : en);
  const actions: SystemAction[] = [];
  const done: string[] = [];

  if (!s) return { actions, reply: "", understood: false };

  // Notes: "note: buy milk" / "פתק: לקנות חלב"
  const note = s.match(/^(?:note|פתק|רשום)\s*[:\-]\s*(.+)$/is);
  if (note) {
    const body = note[1]!.trim();
    actions.push({ kind: "create_note", title: body.split("\n")[0]!.slice(0, 60), body });
    return { actions, reply: t("Saved to Notes.", "נשמר בפתקים."), understood: true };
  }

  // Spaces
  const save = s.match(/(?:save (?:this )?(?:as )?space|שמור (?:את זה )?(?:כ)?מרחב)\s+["']?(.+?)["']?$/i);
  if (save) {
    actions.push({ kind: "save_space", name: save[1]!.trim() });
    return { actions, reply: t(`Space "${save[1]}" saved.`, `המרחב "${save[1]}" נשמר.`), understood: true };
  }
  const sw = s.match(/(?:switch to|go to|עבור ל|עבור למרחב)\s*(?:space\s+)?["']?(.+?)["']?$/i);
  if (sw && !APP_WORDS.some(([re]) => re.test(sw[1]!))) {
    actions.push({ kind: "switch_space", name: sw[1]!.trim() });
    return { actions, reply: t(`Switching to ${sw[1]}.`, `עובר ל־${sw[1]}.`), understood: true };
  }

  // Timer: "timer 5 minutes" / "טיימר 5 דקות"
  const timer = s.match(/(?:timer|טיימר|שעון עצר)\D*(\d+)\s*(sec|second|s\b|שני|min|m\b|דק|hour|h\b|שע)?/i);
  if (timer) {
    const n = Number(timer[1]);
    const unit = (timer[2] ?? "min").toLowerCase();
    const seconds = /^(sec|second|s|שני)/.test(unit) ? n : /^(hour|h|שע)/.test(unit) ? n * 3600 : n * 60;
    actions.push({
      kind: "create_surface",
      spec: { title: t("Timer", "טיימר"), icon: "⏱️", blocks: [{ type: "timer", seconds, label: s }] },
    });
    done.push(t("timer started", "הטיימר הופעל"));
  }

  // Clock: "clock" / "what time is it in Tokyo"
  if (has(s, /\b(clock|time)\b|שעון|מה השעה/i) && !timer) {
    actions.push({
      kind: "create_surface",
      spec: { title: t("Clock", "שעון"), icon: "🕐", blocks: [{ type: "clock" }] },
    });
    done.push(t("clock opened", "השעון נפתח"));
  }

  // Close / arrange
  if (has(s, /\bclose (all|everything)\b|סגור (הכל|הכול|את הכל|את הכול)/i)) {
    actions.push({ kind: "close_windows", target: "all" });
    done.push(t("closed all windows", "כל החלונות נסגרו"));
  } else if (has(s, /\b(tile|arrange|organi[sz]e)\b|סדר|ארגן/i)) {
    actions.push({ kind: "arrange_windows", layout: "tile" });
    done.push(t("windows tiled", "החלונות סודרו"));
  }

  // Open apps
  if (has(s, /\b(open|launch|show|start)\b|פתח|תפתח|הפעל|תראה/i) || s.split(/\s+/).length === 1) {
    const lower = s.toLowerCase();
    for (const app of installed) {
      if (app.name.length > 2 && lower.includes(app.name.toLowerCase())) {
        actions.push({ kind: "open_app", app: app.id });
        done.push(t(`opened ${app.name}`, `נפתח ${app.name}`));
      }
    }
    for (const [re, app] of APP_WORDS) {
      if (re.test(s) && !(app === "terminal" && has(s, /theme|ערכת|נושא|מראה/i)) && !actions.some((a) => a.kind === "open_app")) {
        actions.push({ kind: "open_app", app });
        done.push(t(`opened ${app}`, `נפתח ${app}`));
      }
    }
  }

  // Appearance
  const appearance = has(s, /\b(theme|mode|look|style|wallpaper|color|accent|make it)\b|ערכ|מצב|מראה|עיצוב|רקע|צבע|תעשה/i);
  for (const [re, name] of PRESET_WORDS) {
    if (re.test(s) && (appearance || s.split(/\s+/).length <= 2)) {
      actions.push({ kind: "apply_preset", name });
      done.push(t(`${name} theme applied`, `ערכת ${name} הוחלה`));
      break;
    }
  }
  if (has(s, /\bdark\b|כהה|לילה/i) && appearance) {
    actions.push({ kind: "set_theme", patch: { mode: "dark" } });
    done.push(t("dark mode on", "מצב כהה"));
  } else if (has(s, /\blight\b|בהיר|יום/i) && appearance) {
    actions.push({ kind: "set_theme", patch: { mode: "light", wallpaper: ["#eef1f8", "#dfe6f5", "#f5e9f0"], wallpaperStyle: "mesh" } });
    done.push(t("light mode on", "מצב בהיר"));
  }
  if (appearance) {
    for (const [re, hex] of COLOR_WORDS) {
      if (re.test(s)) {
        actions.push({ kind: "set_theme", patch: { accent: hex } });
        done.push(t("accent updated", "צבע ההדגשה עודכן"));
        break;
      }
    }
  }

  if (!actions.length) {
    return {
      actions,
      understood: false,
      reply: t(
        "I can handle that once an AI provider is connected (Settings → AI). Offline I understand things like “open notes”, “forest theme”, “timer 5 min”, “note: …”.",
        "אוכל לטפל בזה אחרי שיחובר ספק AI (הגדרות ← AI). במצב לא מקוון אני מבין דברים כמו „פתח פתקים”, „ערכת יער”, „טיימר 5 דקות”, „פתק: …”.",
      ),
    };
  }
  const reply = done.join(", ");
  return { actions, reply: reply.charAt(0).toUpperCase() + reply.slice(1) + ".", understood: true };
}

export const PRESET_NAMES = THEME_PRESETS.map((p) => p.name);
