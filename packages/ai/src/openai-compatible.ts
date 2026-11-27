import { buildSystemPrompt, describeContext, SYSTEM_TOOLS } from "@aevora/core";
import { MAX_TOOL_ROUNDS, runToolCall, safeJson } from "./tools.js";
import { ProviderError, providerInfo, type ProviderAdapter, type RunOptions } from "./types.js";

/** Minimal Chat Completions shapes — shared by OpenAI and Ollama's /v1 endpoint. */
interface ChatToolCall {
  id: string;
  type: "function";
  function: { name: string; arguments: string };
}
type ChatMessage =
  | { role: "system" | "user"; content: string }
  | { role: "assistant"; content: string | null; tool_calls?: ChatToolCall[] }
  | { role: "tool"; tool_call_id: string; content: string };

interface ChatResponse {
  choices: { message: { content: string | null; tool_calls?: ChatToolCall[] }; finish_reason: string }[];
}

export const openAICompatibleAdapter: ProviderAdapter = {
  async run({ config, input, context, history = [], execute, onEvent, signal }: RunOptions) {
    const info = providerInfo(config.provider);
    if (info.needsKey && !config.apiKey && !config.relay) throw new ProviderError(`Add your ${info.name} API key in Settings → AI.`);
    const baseUrl = (config.relay ? `${config.relay.baseUrl}/openai` : config.baseUrl || info.defaultBaseUrl || "").replace(/\/+$/, "");
    const key = config.relay ? config.relay.token : config.apiKey;
    const model = config.model || info.defaultModel || "";

    const messages: ChatMessage[] = [
      { role: "system", content: buildSystemPrompt() },
      ...history.map((t) => ({ role: t.role, content: t.text }) as ChatMessage),
      { role: "user", content: `${describeContext(context)}\n\n${input}` },
    ];
    const tools = SYSTEM_TOOLS.map((t) => ({
      type: "function" as const,
      function: { name: t.name, description: t.description, parameters: t.input_schema },
    }));

    let actionCount = 0;
    let reply = "";

    for (let round = 0; round < MAX_TOOL_ROUNDS; round++) {
      onEvent?.({ type: "thinking" });
      let res: Response;
      try {
        res = await fetch(`${baseUrl}/chat/completions`, {
          method: "POST",
          headers: {
            "content-type": "application/json",
            ...(key ? { authorization: `Bearer ${key}` } : {}),
          },
          body: JSON.stringify({ model, messages, tools }),
          signal,
        });
      } catch (err) {
        if (signal?.aborted) throw new ProviderError("Cancelled.");
        throw new ProviderError(`Can't reach ${info.name} at ${baseUrl}.`, true);
      }
      if (!res.ok) {
        const body = await res.text().catch(() => "");
        if (res.status === 401) throw new ProviderError(`${info.name} rejected the API key.`);
        throw new ProviderError(`${info.name} error ${res.status}: ${body.slice(0, 200)}`, res.status >= 500 || res.status === 429);
      }
      const data = (await res.json()) as ChatResponse;
      const msg = data.choices[0]?.message;
      if (!msg) break;

      if (msg.content?.trim()) {
        reply = msg.content.trim();
        onEvent?.({ type: "text", text: reply });
      }
      const calls = msg.tool_calls ?? [];
      if (calls.length === 0) break;

      messages.push({ role: "assistant", content: msg.content, tool_calls: calls });
      for (const call of calls) {
        const r = await runToolCall(call.function.name, safeJson(call.function.arguments), execute, onEvent);
        if (!r.isError) actionCount++;
        messages.push({ role: "tool", tool_call_id: call.id, content: r.content });
      }
    }

    return { reply: reply || (actionCount ? "Done." : ""), actionCount };
  },
};
