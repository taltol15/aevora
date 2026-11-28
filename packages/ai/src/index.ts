import { parseLocalIntent } from "@aevora/core";
import { ProviderError, type ProviderAdapter, type ProviderId, type RunOptions, type RunResult } from "./types.js";

export * from "./types.js";

/** Adapters load on first use, so the shell boots without any provider SDK. */
const ADAPTERS: Record<Exclude<ProviderId, "local">, () => Promise<ProviderAdapter>> = {
  aevora: () => import("./anthropic.js").then((m) => m.anthropicAdapter),
  anthropic: () => import("./anthropic.js").then((m) => m.anthropicAdapter),
  openai: () => import("./openai-compatible.js").then((m) => m.openAICompatibleAdapter),
  ollama: () => import("./openai-compatible.js").then((m) => m.openAICompatibleAdapter),
};

async function runLocal(opts: RunOptions): Promise<{ reply: string; actionCount: number; understood: boolean }> {
  const result = parseLocalIntent(opts.input, opts.context.installedApps);
  let actionCount = 0;
  const errors: string[] = [];
  for (const action of result.actions) {
    try {
      const summary = await opts.execute(action);
      opts.onEvent?.({ type: "action", name: action.kind, ok: true, summary });
      actionCount++;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      opts.onEvent?.({ type: "action", name: action.kind, ok: false, summary: msg });
      errors.push(msg);
    }
  }
  const reply = errors.length && !actionCount ? errors.join(" ") : result.reply;
  return { reply, actionCount, understood: result.understood };
}

/**
 * The Aevora AI service entry point. Routes a user intent to the configured
 * provider; if that provider fails, the on-device engine takes over so the
 * OS keeps responding.
 */
export async function runIntent(opts: RunOptions): Promise<RunResult> {
  const provider = opts.config.provider;
  if (provider === "local") {
    const r = await runLocal(opts);
    return { reply: r.reply, actionCount: r.actionCount, provider };
  }

  try {
    const adapter = await ADAPTERS[provider]();
    const r = await adapter.run(opts);
    return { ...r, provider };
  } catch (err) {
    const reason = err instanceof ProviderError ? err.message : String(err);
    if (opts.signal?.aborted) return { reply: "Cancelled.", actionCount: 0, provider };
    const local = parseLocalIntent(opts.input, opts.context.installedApps);
    if (local.understood) {
      const r = await runLocal(opts);
      return { reply: r.reply, actionCount: r.actionCount, provider: "local", fallbackReason: reason };
    }
    return { reply: reason, actionCount: 0, provider: "local", fallbackReason: reason };
  }
}
export { completeText, type CompleteOptions } from "./complete.js";
