import Anthropic from "@anthropic-ai/sdk";
import { buildSystemPrompt, describeContext, SYSTEM_TOOLS } from "@aevora/core";
import { MAX_TOOL_ROUNDS, runToolCall } from "./tools.js";
import { ProviderError, type ProviderAdapter, type RunOptions } from "./types.js";

/** Models that accept the server-side refusal fallback parameter. */
const FALLBACK_MODELS = new Set([
  "claude-fable-5-2", "claude-fable-5-1", "claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-5",
]);

export const anthropicAdapter: ProviderAdapter = {
  async run({ config, input, context, history = [], execute, onEvent, signal }: RunOptions) {
    if (config.provider === "aevora" && !config.relay) throw new ProviderError("Sign in to Aevora ID to use Aevora AI.");
    if (!config.apiKey && !config.relay) throw new ProviderError("Add your Anthropic API key in Settings → AI.");

    // Either the request goes through the Aevora Cloud relay (the real key
    // stays in the server-side vault; we authenticate with the Aevora
    // session), or straight to Anthropic with the user's own key from this
    // device.
    const client = config.relay
      ? new Anthropic({ apiKey: config.relay.token, baseURL: `${config.relay.baseUrl}/${config.provider === "aevora" ? "aevora" : "anthropic"}`, dangerouslyAllowBrowser: true })
      : new Anthropic({ apiKey: config.apiKey, dangerouslyAllowBrowser: true });
    const model = config.model || (config.provider === "aevora" ? "aevora-smart" : "claude-opus-5-5");

    const messages: Anthropic.Beta.BetaMessageParam[] = [
      ...history.map((t) => ({ role: t.role, content: t.text }) as Anthropic.Beta.BetaMessageParam),
      { role: "user", content: `${describeContext(context)}\n\n${input}` },
    ];
    const tools: Anthropic.Beta.BetaTool[] = SYSTEM_TOOLS.map((t) => ({
      name: t.name,
      description: t.description,
      input_schema: t.input_schema as Anthropic.Beta.BetaTool.InputSchema,
    }));

    let actionCount = 0;
    let reply = "";

    for (let round = 0; round < MAX_TOOL_ROUNDS; round++) {
      onEvent?.({ type: "thinking" });
      let response: Anthropic.Beta.BetaMessage;
      try {
        response = await client.beta.messages.create(
          {
            model,
            max_tokens: 16000,
            system: [{ type: "text", text: buildSystemPrompt(), cache_control: { type: "ephemeral" } }],
            tools,
            messages,
            output_config: { effort: config.effort ?? "low" },
            ...(FALLBACK_MODELS.has(model)
              ? { betas: ["server-side-fallback-2026-07-01"], fallbacks: "default" as const }
              : {}),
          },
          { signal },
        );
      } catch (err) {
        throw toProviderError(err);
      }

      const text = response.content
        .filter((b): b is Anthropic.Beta.BetaTextBlock => b.type === "text")
        .map((b) => b.text)
        .join("")
        .trim();
      if (text) {
        reply = text;
        onEvent?.({ type: "text", text });
      }

      if (response.stop_reason === "refusal") {
        return { reply: reply || "I can't help with that request.", actionCount };
      }

      const toolUses = response.content.filter(
        (b): b is Anthropic.Beta.BetaToolUseBlock => b.type === "tool_use",
      );
      if (response.stop_reason !== "tool_use" || toolUses.length === 0) break;

      messages.push({ role: "assistant", content: response.content });
      const results: Anthropic.Beta.BetaToolResultBlockParam[] = [];
      for (const use of toolUses) {
        const r = await runToolCall(use.name, use.input, execute, onEvent);
        if (!r.isError) actionCount++;
        results.push({ type: "tool_result", tool_use_id: use.id, content: r.content, is_error: r.isError });
      }
      // All results for one turn go back in a single user message.
      messages.push({ role: "user", content: results });
    }

    return { reply: reply || (actionCount ? "Done." : ""), actionCount };
  },
};

function toProviderError(err: unknown): ProviderError {
  if (err instanceof Anthropic.AuthenticationError) return new ProviderError(`Anthropic rejected the API key. ${err.message}`.trim());
  if (err instanceof Anthropic.PermissionDeniedError) return new ProviderError("This key can't use the selected model.");
  if (err instanceof Anthropic.NotFoundError) return new ProviderError("Model not found — check the model name in Settings.");
  if (err instanceof Anthropic.RateLimitError) return new ProviderError(serverMessage(err) ?? "Rate limited. Try again shortly.", true);
  if (err instanceof Anthropic.APIConnectionError) return new ProviderError("Can't reach Anthropic — are you offline?", true);
  if (err instanceof Anthropic.APIUserAbortError) return new ProviderError("Cancelled.");
  if (err instanceof Anthropic.APIError) return new ProviderError(serverMessage(err) ?? `AI error: ${err.message}`, (err.status ?? 0) >= 500);
  return new ProviderError(err instanceof Error ? err.message : String(err));
}

/** The human-readable message the server put in its error body, if any. */
export function serverMessage(err: { message: string; error?: unknown }): string | null {
  const body = err.error as { error?: { message?: unknown }; message?: unknown } | undefined;
  const direct = body?.error?.message ?? body?.message;
  if (typeof direct === "string" && direct) return direct;
  const m = /\{.*\}/s.exec(err.message);
  if (m) {
    try {
      const parsed = JSON.parse(m[0]) as { error?: { message?: string }; message?: string };
      return parsed.error?.message ?? parsed.message ?? null;
    } catch {
      return null;
    }
  }
  return null;
}
