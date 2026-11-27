/**
 * Aevora theme engine.
 *
 * A theme is plain data. Anything that can change it — the Settings app, the
 * AI, a theme from the Store — goes through `sanitizeTheme`, so no caller can
 * inject arbitrary CSS: colors must be hex, numbers are clamped, and the
 * wallpaper is described as data (colors + style), never as a raw CSS string.
 */

export type ThemeMode = "dark" | "light";
export type WallpaperStyle = "mesh" | "linear" | "radial" | "aurora" | "solid";
export type FontFamily = "system" | "rounded" | "mono" | "serif";

export interface Theme {
  name: string;
  mode: ThemeMode;
  /** Primary accent color, hex. */
  accent: string;
  /** 2–5 hex colors the wallpaper is generated from. */
  wallpaper: string[];
  wallpaperStyle: WallpaperStyle;
  /** Window/glass opacity, 0.3–1. Lower = more translucent. */
  glass: number;
  /** Corner radius in px, 0–28. */
  radius: number;
  font: FontFamily;
  /** Animate the wallpaper slowly. */
  motion: boolean;
}

export const DEFAULT_THEME: Theme = {
  name: "Aurora",
  mode: "dark",
  accent: "#7c8cff",
  wallpaper: ["#0b1026", "#3b2a8c", "#0f6e8c", "#c2407a"],
  wallpaperStyle: "aurora",
  glass: 0.62,
  radius: 16,
  font: "system",
  motion: true,
};

export const THEME_PRESETS: Theme[] = [
  DEFAULT_THEME,
  {
    name: "Forest",
    mode: "dark",
    accent: "#5fd08a",
    wallpaper: ["#06140d", "#12402a", "#2f6b3a", "#9bbf6a"],
    wallpaperStyle: "mesh",
    glass: 0.66,
    radius: 18,
    font: "rounded",
    motion: true,
  },
  {
    name: "Paper",
    mode: "light",
    accent: "#e2553f",
    wallpaper: ["#f7f3ea", "#efe4cf", "#f3d9c4"],
    wallpaperStyle: "linear",
    glass: 0.86,
    radius: 10,
    font: "serif",
    motion: false,
  },
  {
    name: "Sunset",
    mode: "dark",
    accent: "#ffb347",
    wallpaper: ["#1a0b2e", "#7a1f5c", "#e0573a", "#ffb347"],
    wallpaperStyle: "linear",
    glass: 0.58,
    radius: 20,
    font: "rounded",
    motion: true,
  },
  {
    name: "Terminal",
    mode: "dark",
    accent: "#39ff88",
    wallpaper: ["#020604", "#04140b"],
    wallpaperStyle: "radial",
    glass: 0.9,
    radius: 4,
    font: "mono",
    motion: false,
  },
];

const HEX = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i;
const NAMED: Record<string, string> = {
  black: "#000000", white: "#ffffff", red: "#e5484d", green: "#46a758",
  blue: "#3e63dd", purple: "#8e4ec6", pink: "#d6409f", orange: "#f76b15",
  yellow: "#ffe629", teal: "#12a594", cyan: "#00a2c7", gray: "#8b8d98",
  grey: "#8b8d98", gold: "#ffb347", navy: "#0b1a3a", forest: "#1f5130",
};

/** Accepts hex or a small set of color names; returns normalized 6-digit hex or null. */
export function normalizeColor(input: unknown): string | null {
  if (typeof input !== "string") return null;
  const raw = input.trim().toLowerCase();
  const value = NAMED[raw] ?? raw;
  if (!HEX.test(value)) return null;
  if (value.length === 4) {
    return "#" + [...value.slice(1)].map((c) => c + c).join("");
  }
  return value;
}

const clamp = (n: number, min: number, max: number) => Math.min(max, Math.max(min, n));
const oneOf = <T extends string>(v: unknown, options: readonly T[], fallback: T): T =>
  typeof v === "string" && (options as readonly string[]).includes(v) ? (v as T) : fallback;

/**
 * Merge an untrusted partial theme onto a base theme. Invalid fields are
 * dropped (the base value is kept), never passed through.
 */
export function sanitizeTheme(patch: unknown, base: Theme = DEFAULT_THEME): Theme {
  const p = (patch && typeof patch === "object" ? patch : {}) as Record<string, unknown>;
  const wallpaper = Array.isArray(p.wallpaper)
    ? p.wallpaper.map(normalizeColor).filter((c): c is string => c !== null).slice(0, 5)
    : [];
  return {
    name: typeof p.name === "string" && p.name.trim() ? p.name.trim().slice(0, 40) : base.name,
    mode: oneOf(p.mode, ["dark", "light"] as const, base.mode),
    accent: normalizeColor(p.accent) ?? base.accent,
    wallpaper: wallpaper.length >= 1 ? wallpaper : base.wallpaper,
    wallpaperStyle: oneOf(
      p.wallpaperStyle,
      ["mesh", "linear", "radial", "aurora", "solid"] as const,
      base.wallpaperStyle,
    ),
    glass: typeof p.glass === "number" && Number.isFinite(p.glass) ? clamp(p.glass, 0.3, 1) : base.glass,
    radius:
      typeof p.radius === "number" && Number.isFinite(p.radius) ? Math.round(clamp(p.radius, 0, 28)) : base.radius,
    font: oneOf(p.font, ["system", "rounded", "mono", "serif"] as const, base.font),
    motion: typeof p.motion === "boolean" ? p.motion : base.motion,
  };
}

function hexToRgb(hex: string): [number, number, number] {
  const h = normalizeColor(hex) ?? "#000000";
  return [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)) as [number, number, number];
}

/** Relative luminance (WCAG), 0–1. */
export function luminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

const FONT_STACKS: Record<FontFamily, string> = {
  system: `"Inter", "Segoe UI", system-ui, -apple-system, "Heebo", sans-serif`,
  rounded: `"Nunito", "Varela Round", ui-rounded, system-ui, sans-serif`,
  mono: `"JetBrains Mono", "Fira Code", ui-monospace, "SF Mono", Menlo, monospace`,
  serif: `"Source Serif 4", "Frank Ruhl Libre", Georgia, ui-serif, serif`,
};

export function wallpaperCss(theme: Theme): string {
  const c = theme.wallpaper;
  const at = (i: number) => c[i % c.length]!;
  switch (theme.wallpaperStyle) {
    case "solid":
      return at(0);
    case "linear":
      return `linear-gradient(135deg, ${c.join(", ")})`;
    case "radial":
      return `radial-gradient(circle at 50% 35%, ${c.slice().reverse().join(", ")})`;
    case "mesh":
      return [
        `radial-gradient(at 15% 20%, ${at(1)} 0px, transparent 55%)`,
        `radial-gradient(at 85% 15%, ${at(2)} 0px, transparent 50%)`,
        `radial-gradient(at 70% 85%, ${at(3)} 0px, transparent 55%)`,
        `radial-gradient(at 20% 90%, ${at(2)} 0px, transparent 45%)`,
        at(0),
      ].join(", ");
    case "aurora":
    default:
      return [
        `radial-gradient(ellipse 80% 50% at 20% 10%, ${at(1)}cc, transparent 60%)`,
        `radial-gradient(ellipse 60% 60% at 90% 30%, ${at(2)}aa, transparent 60%)`,
        `radial-gradient(ellipse 70% 50% at 50% 100%, ${at(3)}99, transparent 65%)`,
        `linear-gradient(180deg, ${at(0)}, ${at(0)})`,
      ].join(", ");
  }
}

/** Convert a theme into CSS custom properties for the shell. */
export function themeToCssVars(theme: Theme): Record<string, string> {
  const dark = theme.mode === "dark";
  const [r, g, b] = hexToRgb(theme.accent);
  const surface = dark ? "18, 20, 32" : "255, 255, 255";
  return {
    "--ae-accent": theme.accent,
    "--ae-accent-rgb": `${r}, ${g}, ${b}`,
    "--ae-on-accent": luminance(theme.accent) > 0.45 ? "#0b0d14" : "#ffffff",
    "--ae-wallpaper": wallpaperCss(theme),
    "--ae-surface": `rgba(${surface}, ${theme.glass})`,
    "--ae-surface-strong": `rgba(${surface}, ${Math.min(1, theme.glass + 0.2)})`,
    "--ae-surface-soft": dark ? "rgba(255,255,255,0.06)" : "rgba(0,0,0,0.045)",
    "--ae-border": dark ? "rgba(255,255,255,0.12)" : "rgba(0,0,0,0.1)",
    "--ae-text": dark ? "#eef0ff" : "#15161c",
    "--ae-text-dim": dark ? "rgba(238,240,255,0.62)" : "rgba(21,22,28,0.6)",
    "--ae-shadow": dark ? "0 24px 60px rgba(0,0,0,0.45)" : "0 20px 50px rgba(30,30,60,0.18)",
    "--ae-radius": `${theme.radius}px`,
    "--ae-font": FONT_STACKS[theme.font],
    "--ae-motion": theme.motion ? "running" : "paused",
  };
}
