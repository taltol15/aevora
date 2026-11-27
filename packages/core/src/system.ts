/**
 * The system action vocabulary: everything the AI (or any other caller such
 * as the terminal or a surface button) can ask the OS to do. Providers see
 * these as tools; the shell executes them.
 */
import type { Theme } from "./theme.js";
import type { WidgetSpec } from "./widget.js";
import { WIDGET_BLOCK_SCHEMA } from "./widget.js";

export const BUILTIN_APPS = [
  { id: "welcome", name: "Welcome", icon: "✦", description: "Introduction to Aevora" },
  { id: "notes", name: "Notes", icon: "📝", description: "Write and keep notes" },
  { id: "files", name: "Files", icon: "📁", description: "Browse the Aevora file system" },
  { id: "terminal", name: "Terminal", icon: "⌨️", description: "Aevora shell" },
  { id: "store", name: "Store", icon: "🛍️", description: "Discover, install and publish apps" },
  { id: "settings", name: "Settings", icon: "⚙️", description: "AI provider, appearance, spaces" },
] as const;

export type AppId = (typeof BUILTIN_APPS)[number]["id"];
export const APP_IDS = BUILTIN_APPS.map((a) => a.id) as AppId[];
export const isAppId = (v: unknown): v is AppId => typeof v === "string" && (APP_IDS as string[]).includes(v);
/** Ids of installed apps look like "dev.aevora.calculator". */
export const isInstalledAppId = (v: unknown): v is string =>
  typeof v === "string" && /^[a-z][a-z0-9-]*(\.[a-z0-9][a-z0-9-]*){2,}$/.test(v);

export type SystemAction =
  | { kind: "open_app"; app: string }
  | { kind: "open_store"; query?: string }
  | { kind: "close_windows"; target: "all" | "focused" | AppId }
  | { kind: "arrange_windows"; layout: "tile" | "cascade" }
  | { kind: "set_theme"; patch: Partial<Theme> }
  | { kind: "apply_preset"; name: string }
  | { kind: "create_surface"; spec: WidgetSpec }
  | { kind: "create_note"; title: string; body: string }
  | { kind: "save_space"; name: string }
  | { kind: "switch_space"; name: string }
  | { kind: "notify"; message: string };

/** Live snapshot of the OS the AI receives with every request. */
export interface SystemContext {
  now: string;
  device: "desktop" | "mobile";
  theme: Theme;
  presets: string[];
  windows: { id: string; title: string; app: string; focused: boolean }[];
  installedApps: { id: string; name: string; description: string }[];
  spaces: string[];
  activeSpace: string | null;
  notes: { title: string; preview: string }[];
}

export interface ToolDefinition {
  name: string;
  description: string;
  input_schema: Record<string, unknown>;
}

const HEX_PATTERN = "^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$";

/** Provider-neutral tool definitions. Adapters translate these to each API. */
export const SYSTEM_TOOLS: ToolDefinition[] = [
  {
    name: "open_app",
    description:
      `Open an app (or focus it if already open). Built-in apps: ${APP_IDS.join(", ")}. ` +
      "Installed apps are opened by their id from installedApps in the system context.",
    input_schema: {
      type: "object",
      properties: { app: { type: "string", description: "A built-in app name or an installed app id" } },
      required: ["app"],
      additionalProperties: false,
    },
  },
  {
    name: "open_store",
    description:
      "Open the Aevora Store, optionally searching for apps. Use this when the user wants an app they " +
      "don't have. You can't install apps yourself: the user reviews permissions and installs.",
    input_schema: {
      type: "object",
      properties: { query: { type: "string", description: "What to search for" } },
      additionalProperties: false,
    },
  },
  {
    name: "close_windows",
    description: "Close windows: 'all', 'focused', or every window of a given app id.",
    input_schema: {
      type: "object",
      properties: { target: { type: "string", enum: ["all", "focused", ...APP_IDS] } },
      required: ["target"],
      additionalProperties: false,
    },
  },
  {
    name: "arrange_windows",
    description: "Rearrange open windows on the desktop.",
    input_schema: {
      type: "object",
      properties: { layout: { type: "string", enum: ["tile", "cascade"] } },
      required: ["layout"],
      additionalProperties: false,
    },
  },
  {
    name: "set_theme",
    description:
      "Restyle the whole OS. Send only the fields to change. Pick colors that match the mood the user " +
      "describes and keep text readable: dark mode wants dark wallpapers, light mode light ones.",
    input_schema: {
      type: "object",
      properties: {
        name: { type: "string", description: "Short name for this look" },
        mode: { type: "string", enum: ["dark", "light"] },
        accent: { type: "string", pattern: HEX_PATTERN, description: "Accent hex color" },
        wallpaper: {
          type: "array",
          items: { type: "string", pattern: HEX_PATTERN },
          minItems: 2,
          maxItems: 5,
          description: "Wallpaper colors, darkest/base first",
        },
        wallpaperStyle: { type: "string", enum: ["mesh", "linear", "radial", "aurora", "solid"] },
        glass: { type: "number", minimum: 0.3, maximum: 1, description: "Window opacity" },
        radius: { type: "number", minimum: 0, maximum: 28, description: "Corner radius px" },
        font: { type: "string", enum: ["system", "rounded", "mono", "serif"] },
        motion: { type: "boolean", description: "Animated wallpaper" },
      },
      additionalProperties: false,
    },
  },
  {
    name: "apply_preset",
    description: "Apply one of the built-in theme presets by name.",
    input_schema: {
      type: "object",
      properties: { name: { type: "string" } },
      required: ["name"],
      additionalProperties: false,
    },
  },
  {
    name: "create_surface",
    description:
      "Generate a live UI surface (a window composed on the fly) for the user: dashboards, plans, " +
      "checklists, timers, comparisons, summaries. Prefer this over long text answers whenever the " +
      "answer has structure. Buttons carry an `intent` that is sent back to you when clicked.",
    input_schema: {
      type: "object",
      properties: {
        title: { type: "string" },
        icon: { type: "string", description: "A single emoji" },
        blocks: { type: "array", items: WIDGET_BLOCK_SCHEMA, minItems: 1 },
      },
      required: ["title", "blocks"],
    },
  },
  {
    name: "create_note",
    description: "Save a note in the Notes app.",
    input_schema: {
      type: "object",
      properties: { title: { type: "string" }, body: { type: "string" } },
      required: ["title", "body"],
      additionalProperties: false,
    },
  },
  {
    name: "save_space",
    description: "Save the current theme and open windows as a named Space (e.g. 'Morning', 'Work').",
    input_schema: {
      type: "object",
      properties: { name: { type: "string" } },
      required: ["name"],
      additionalProperties: false,
    },
  },
  {
    name: "switch_space",
    description: "Switch to a saved Space, restoring its theme and windows.",
    input_schema: {
      type: "object",
      properties: { name: { type: "string" } },
      required: ["name"],
      additionalProperties: false,
    },
  },
  {
    name: "notify",
    description: "Show a short system notification.",
    input_schema: {
      type: "object",
      properties: { message: { type: "string" } },
      required: ["message"],
      additionalProperties: false,
    },
  },
];

export function buildSystemPrompt(): string {
  return [
    "You are Aevora, the AI that is built into the Aevora operating system. You are not a chatbot",
    "sitting on top of the OS — you are the OS's intent layer. The user types what they want into the",
    "intent bar and you make it happen by calling system tools.",
    "",
    "How to act:",
    "- Do things, don't describe them. If the user asks to open, change, arrange or create something,",
    "  call the tools. Several tool calls in one turn are fine.",
    "- When an answer has structure (plans, numbers, comparisons, steps, schedules), build a surface",
    "  with create_surface instead of writing paragraphs.",
    "- Style requests (\"make it feel like a forest\", \"calmer\", \"more contrast\") map to set_theme.",
    "- After acting, reply with one short sentence confirming what you did. Plain text, no markdown.",
    "- Reply in the user's language (Hebrew, English, or anything else). Surfaces too.",
    "- You only know what the system context and the user tell you. Never invent personal data such as",
    "  emails, bank balances or calendar events; if a request needs data Aevora doesn't have yet, say so",
    "  briefly and offer what you can do (e.g. a template surface the user can fill in).",
  ].join("\n");
}

export function describeContext(ctx: SystemContext): string {
  return [
    "<system_context>",
    JSON.stringify(ctx),
    "</system_context>",
  ].join("\n");
}
