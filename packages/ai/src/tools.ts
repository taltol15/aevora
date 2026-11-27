import { parseToolCall } from "@aevora/core";
import type { ActionExecutor, AgentEvent } from "./types.js";

export const MAX_TOOL_ROUNDS = 8;

/**
 * Validate and run one tool call from any provider. Invalid calls are not
 * executed; the error goes back to the model so it can correct itself.
 */
export async function runToolCall(
  name: string,
  input: unknown,
  execute: ActionExecutor,
  onEvent?: (e: AgentEvent) => void,
): Promise<{ content: string; isError: boolean }> {
  const parsed = parseToolCall(name, input);
  if (!parsed.ok) {
    onEvent?.({ type: "action", name, ok: false, summary: parsed.error });
    return { content: `Error: ${parsed.error}`, isError: true };
  }
  try {
    const result = await execute(parsed.action);
    onEvent?.({ type: "action", name, ok: true, summary: result });
    return { content: result, isError: false };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    onEvent?.({ type: "action", name, ok: false, summary: msg });
    return { content: `Error: ${msg}`, isError: true };
  }
}

/** Parse a JSON string of tool arguments without throwing. */
export function safeJson(raw: string | undefined): unknown {
  if (!raw) return {};
  try {
    return JSON.parse(raw);
  } catch {
    return {};
  }
}
