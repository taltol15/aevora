import type { SystemAction, SystemContext } from "@aevora/core";

/**
 * Where intelligence comes from. Apps never talk to these directly — they
 * call the system AI service, which routes to whichever provider is set.
 *
 * - local:     on-device intent engine, no network (always available)
 * - aevora:    Aevora AI, included with an Aevora ID (runs on Aevora Cloud)
 * - anthropic / openai / ollama: bring your own key / server
 */
export type ProviderId = "local" | "aevora" | "anthropic" | "openai" | "ollama";

export type Effort = "low" | "medium" | "high";

export interface ProviderConfig {
  provider: ProviderId;
  apiKey?: string;
  model?: string;
  baseUrl?: string;
  effort?: Effort;
  /** Use the key stored in the Aevora ID vault (requests go through Aevora Cloud). */
  useVault?: boolean;
  /**
   * Runtime only, set by the shell: send requests through the Aevora Cloud
   * relay, authenticated with the Aevora session instead of a provider key.
   */
  relay?: { baseUrl: string; token: string };
}

export interface ProviderInfo {
  id: ProviderId;
  name: string;
  needsKey: boolean;
  defaultModel?: string;
  defaultBaseUrl?: string;
  keyHint?: string;
  note: string;
}

export const PROVIDERS: ProviderInfo[] = [
  {
    id: "local",
    name: "On-device (offline)",
    needsKey: false,
    note: "Built-in intent engine. Works offline, understands common commands in English and Hebrew.",
  },
  {
    id: "aevora",
    name: "Aevora AI",
    needsKey: false,
    defaultModel: "aevora-smart",
    note: "Included with your Aevora ID. No key needed: your Aevora Cloud provides it, with a daily allowance.",
  },
  {
    id: "anthropic",
    name: "Anthropic Claude",
    needsKey: true,
    defaultModel: "claude-opus-5-5",
    keyHint: "sk-ant-…",
    note: "Your own Anthropic API key (console.anthropic.com). A Claude.ai subscription is not an API key.",
  },
  {
    id: "openai",
    name: "OpenAI",
    needsKey: true,
    defaultModel: "gpt-5",
    defaultBaseUrl: "https://api.openai.com/v1",
    keyHint: "sk-…",
    note: "Your own OpenAI API key, or any OpenAI-compatible endpoint.",
  },
  {
    id: "ollama",
    name: "Ollama (local server)",
    needsKey: false,
    defaultModel: "llama3.2",
    defaultBaseUrl: "http://localhost:11434/v1",
    note: "A model running on your own machine. Start Ollama with OLLAMA_ORIGINS set to allow this page.",
  },
];

export const providerInfo = (id: ProviderId) => PROVIDERS.find((p) => p.id === id) ?? PROVIDERS[0]!;

export type AgentEvent =
  | { type: "thinking" }
  | { type: "action"; name: string; ok: boolean; summary: string }
  | { type: "text"; text: string };

export interface Turn {
  role: "user" | "assistant";
  text: string;
}

/** Executes a validated action inside the shell and reports back to the model. */
export type ActionExecutor = (action: SystemAction) => string | Promise<string>;

export interface RunOptions {
  config: ProviderConfig;
  input: string;
  context: SystemContext;
  history?: Turn[];
  execute: ActionExecutor;
  onEvent?: (event: AgentEvent) => void;
  signal?: AbortSignal;
}

export interface RunResult {
  reply: string;
  actionCount: number;
  provider: ProviderId;
  /** Set when the configured provider failed and the local engine answered instead. */
  fallbackReason?: string;
}

/** A provider adapter runs the full tool loop for one user request. */
export interface ProviderAdapter {
  run(opts: RunOptions): Promise<{ reply: string; actionCount: number }>;
}

export class ProviderError extends Error {
  constructor(message: string, readonly retryable = false) {
    super(message);
    this.name = "ProviderError";
  }
}
