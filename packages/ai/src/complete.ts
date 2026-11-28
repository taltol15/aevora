/**
 * Plain text completion for apps (`aevora.ai.complete`). Unlike runIntent,
 * this gets no system tools: an app can ask the model for text, never make
 * it act on the OS.
 */
import { ProviderError, providerInfo, type ProviderConfig } from "./types.js";

export interface CompleteOptions {
  config: ProviderConfig;
  prompt: string;
  system?: string;
  signal?: AbortSignal;
}

export async function completeText({ config, prompt, system, signal }: CompleteOptions): Promise<string> {
  if (config.provider === "local") {
    throw new ProviderError("This app uses AI. Connect an AI provider in Settings → AI.");
  }
  const info = providerInfo(config.provider);
  if (info.needsKey && !config.apiKey && !config.relay) throw new ProviderError(`Add your ${info.name} API key in Settings → AI.`);

  if (config.provider === "aevora" && !config.relay) throw new ProviderError("Sign in to Aevora ID to use Aevora AI.");
  if (config.provider === "anthropic" || config.provider === "aevora") {
    const { default: Anthropic } = await import("@anthropic-ai/sdk");
    const { serverMessage } = await import("./anthropic.js");
    const client = config.relay
      ? new Anthropic({ apiKey: config.relay.token, baseURL: `${config.relay.baseUrl}/${config.provider === "aevora" ? "aevora" : "anthropic"}`, dangerouslyAllowBrowser: true })
      : new Anthropic({ apiKey: config.apiKey, dangerouslyAllowBrowser: true });
    try {
      const res = await client.messages.create(
        {
          // Apps get the fast tier on Aevora AI.
          model: config.provider === "aevora" ? "aevora-fast" : config.model || "claude-opus-5-5",
          max_tokens: 16000,
          ...(system ? { system } : {}),
          messages: [{ role: "user", content: prompt }],
          output_config: { effort: config.effort ?? "low" },
        },
        { signal },
      );
      if (res.stop_reason === "refusal") throw new ProviderError("The AI declined this request.");
      return res.content.flatMap((b) => (b.type === "text" ? [b.text] : [])).join("").trim();
    } catch (err) {
      if (err instanceof ProviderError) throw err;
      if (err instanceof Anthropic.APIError) throw new ProviderError(serverMessage(err) ?? `AI error: ${err.message}`);
      throw new ProviderError(err instanceof Error ? err.message : String(err));
    }
  }

  const baseUrl = (config.relay ? `${config.relay.baseUrl}/openai` : config.baseUrl || info.defaultBaseUrl || "").replace(/\/+$/, "");
  const key = config.relay ? config.relay.token : config.apiKey;
  let res: Response;
  try {
    res = await fetch(`${baseUrl}/chat/completions`, {
      method: "POST",
      headers: { "content-type": "application/json", ...(key ? { authorization: `Bearer ${key}` } : {}) },
      body: JSON.stringify({
        model: config.model || info.defaultModel,
        messages: [...(system ? [{ role: "system", content: system }] : []), { role: "user", content: prompt }],
      }),
      signal,
    });
  } catch {
    throw new ProviderError(`Can't reach ${info.name}.`);
  }
  if (!res.ok) throw new ProviderError(`${info.name} error ${res.status}`);
  const data = (await res.json()) as { choices?: { message?: { content?: string } }[] };
  return data.choices?.[0]?.message?.content?.trim() ?? "";
}
