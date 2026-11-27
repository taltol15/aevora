import { THEME_PRESETS, listDir, uniqueFilePath, writeFile, type SystemAction, type SystemContext } from "@aevora/core";
import { runIntent, type AgentEvent, type RunResult } from "@aevora/ai";
import { useOS } from "./store";

export const isMobileViewport = () => typeof window !== "undefined" && window.innerWidth < 760;

/** Execute one validated system action against the OS state. Returns a summary for the model. */
export function executeAction(action: SystemAction): string {
  const os = useOS.getState();
  switch (action.kind) {
    case "open_app":
      os.openWindow(action.app);
      return `Opened ${action.app}.`;
    case "close_windows": {
      const targets =
        action.target === "all"
          ? os.windows
          : action.target === "focused"
            ? os.windows.filter((w) => w.id === os.focusedId)
            : os.windows.filter((w) => w.app === action.target);
      targets.forEach((w) => os.closeWindow(w.id));
      return `Closed ${targets.length} window(s).`;
    }
    case "arrange_windows":
      os.arrange(action.layout);
      return `Windows arranged: ${action.layout}.`;
    case "set_theme":
      os.setTheme(action.patch);
      return `Theme updated: ${Object.keys(action.patch).join(", ")}.`;
    case "apply_preset":
      if (os.applyPreset(action.name)) return `Applied preset ${action.name}.`;
      throw new Error(`No preset named "${action.name}". Available: ${THEME_PRESETS.map((p) => p.name).join(", ")}`);
    case "create_surface":
      os.openWindow("surface", { surface: action.spec, title: action.spec.title, icon: action.spec.icon ?? "✦" });
      return `Surface "${action.spec.title}" is on screen.`;
    case "create_note": {
      const path = uniqueFilePath(os.vfs, "/Notes", action.title);
      os.setVfs((t) => writeFile(t, path, action.body));
      os.openWindow("notes", { arg: path });
      return `Note saved at ${path}.`;
    }
    case "save_space":
      os.saveSpace(action.name);
      return `Space "${action.name}" saved.`;
    case "switch_space":
      if (os.switchSpace(action.name)) return `Switched to space "${action.name}".`;
      throw new Error(`No space named "${action.name}". Saved spaces: ${os.spaces.map((s) => s.name).join(", ") || "none"}`);
    case "notify":
      os.notify(action.message);
      return "Notification shown.";
  }
}

export function buildContext(): SystemContext {
  const os = useOS.getState();
  return {
    now: new Date().toString(),
    device: isMobileViewport() ? "mobile" : "desktop",
    theme: os.theme,
    presets: THEME_PRESETS.map((p) => p.name),
    windows: os.windows.map((w) => ({ id: w.id, title: w.title, app: w.app, focused: w.id === os.focusedId })),
    spaces: os.spaces.map((s) => s.name),
    activeSpace: os.activeSpace,
    notes: listDir(os.vfs, "/Notes")
      .filter((e) => e.type === "file")
      .slice(0, 20)
      .map((e) => ({ title: e.name.replace(/\.md$/, ""), preview: (os.vfs[e.path]?.content ?? "").slice(0, 120) })),
  };
}

/** Send a user intent through the system AI service. Used by the intent bar, terminal and surface buttons. */
export async function submitIntent(
  input: string,
  onEvent?: (e: AgentEvent) => void,
  signal?: AbortSignal,
): Promise<RunResult> {
  const os = useOS.getState();
  const vaulted = os.ai.useVault && os.account && (os.ai.provider === "anthropic" || os.ai.provider === "openai");
  const result = await runIntent({
    config: vaulted
      ? { ...os.ai, apiKey: undefined, relay: { baseUrl: `${location.origin}/api/ai`, token: os.account!.token } }
      : os.ai,
    input,
    context: buildContext(),
    history: os.history,
    execute: executeAction,
    onEvent,
    signal,
  });
  if (result.reply) {
    useOS.getState().pushHistory([
      { role: "user", text: input },
      { role: "assistant", text: result.reply },
    ]);
  }
  return result;
}
