/**
 * Aevora AI: managed AI included with an Aevora ID. The server holds one
 * Anthropic key; signed-in people use it without a key of their own.
 *
 *  - Routing: clients ask for a tier ("aevora-fast" / "aevora-smart"); the
 *    server picks the actual model, so it can change models without updates.
 *  - Budgets: a daily cap per person and a monthly cap for the whole server,
 *    metered from the real token usage of every response.
 *  - Safety: only plain Messages requests pass. No streaming, no server-side
 *    tools that cost extra, output capped.
 */
import { Hono, type Context } from "hono";
import type { CloudConfig } from "./config.js";
import type { Db } from "./db.js";
import { bearer, resolveSession, type SessionUser } from "./sessions.js";

/** US dollars per million tokens: [input, output]. Unknown models are priced high on purpose. */
const PRICES: Record<string, [number, number]> = {
  "claude-fable-5-2": [8, 40],
  "claude-opus-5-5": [4, 20],
  "claude-opus-5": [5, 25],
  "claude-opus-4-8": [5, 25],
  "claude-sonnet-5-5": [2, 10],
  "claude-sonnet-5": [2, 10],
  "claude-haiku-5-5": [0.1, 0.5],
};
const UNKNOWN_PRICE: [number, number] = [10, 50];

/** Models that accept the server-side refusal fallback. */
const FALLBACK_MODELS = new Set(["claude-fable-5-2", "claude-fable-5-1", "claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-5"]);

const MAX_OUTPUT_TOKENS = 16000;
const ALLOWED_FIELDS = new Set(["model", "max_tokens", "system", "messages", "tools", "tool_choice", "output_config", "thinking", "stop_sequences", "metadata"]);

export interface Usage {
  input_tokens?: number;
  output_tokens?: number;
  cache_read_input_tokens?: number | null;
  cache_creation_input_tokens?: number | null;
}

/** Cost of one response, in millionths of a dollar. */
export function costMicros(model: string, usage: Usage): number {
  const [inPrice, outPrice] = PRICES[model] ?? UNKNOWN_PRICE;
  const input =
    (usage.input_tokens ?? 0) +
    (usage.cache_creation_input_tokens ?? 0) * 1.25 +
    (usage.cache_read_input_tokens ?? 0) * 0.1;
  return Math.ceil(input * inPrice + (usage.output_tokens ?? 0) * outPrice);
}

const usd = (micros: number) => Math.round(micros) / 1_000_000;

const anthropicError = (c: Context, status: 400 | 401 | 403 | 429 | 502 | 503, type: string, message: string) =>
  c.json({ type: "error", error: { type, message } }, status);

export function aevoraAIRoutes(db: Db, config: CloudConfig) {
  const ai = config.ai;
  const enabled = () => Boolean(ai.anthropicKey);
  const dailyLimit = (u: SessionUser) => (u.role === "owner" ? ai.ownerDailyUsd : ai.memberDailyUsd) * 1_000_000;

  const spentToday = async (userId: string) =>
    Number(
      (await db.query<{ c: string | null }>(
        "SELECT cost_micros AS c FROM ai_usage WHERE user_id = $1 AND day = (now() AT TIME ZONE 'UTC')::date",
        [userId],
      ))[0]?.c ?? 0,
    );
  const spentThisMonth = async () =>
    Number(
      (await db.query<{ c: string | null }>(
        "SELECT COALESCE(SUM(cost_micros), 0) AS c FROM ai_usage WHERE day >= date_trunc('month', now() AT TIME ZONE 'UTC')::date",
      ))[0]?.c ?? 0,
    );

  const record = async (userId: string, usage: Usage, cost: number) => {
    await db.query(
      `INSERT INTO ai_usage (user_id, day, requests, input_tokens, output_tokens, cost_micros)
       VALUES ($1, (now() AT TIME ZONE 'UTC')::date, 1, $2, $3, $4)
       ON CONFLICT (user_id, day) DO UPDATE SET
         requests = ai_usage.requests + 1,
         input_tokens = ai_usage.input_tokens + $2,
         output_tokens = ai_usage.output_tokens + $3,
         cost_micros = ai_usage.cost_micros + $4`,
      [userId, (usage.input_tokens ?? 0) + (usage.cache_read_input_tokens ?? 0) + (usage.cache_creation_input_tokens ?? 0), usage.output_tokens ?? 0, cost],
    );
  };

  const status = new Hono();
  status.get("/status", async (c) => {
    const user = await resolveSession(db, bearer(c));
    const base = {
      enabled: enabled(),
      models: { fast: ai.fastModel, smart: ai.smartModel },
    };
    if (!user) return c.json(base);
    const today = await spentToday(user.userId);    const out: Record<string, unknown> = {
      ...base,
      usage: { todayUsd: usd(today), dailyLimitUsd: usd(dailyLimit(user)) },
    };
    if (user.role === "owner") {
      const rows = await db.query<{ name: string; today: string; month: string; requests: string }>(
        `SELECT u.name,
                COALESCE(SUM(a.cost_micros) FILTER (WHERE a.day = (now() AT TIME ZONE 'UTC')::date), 0) AS today,
                COALESCE(SUM(a.cost_micros), 0) AS month,
                COALESCE(SUM(a.requests), 0) AS requests
         FROM users u LEFT JOIN ai_usage a ON a.user_id = u.id AND a.day >= date_trunc('month', now() AT TIME ZONE 'UTC')::date
         GROUP BY u.id, u.name ORDER BY month DESC, u.name LIMIT 100`,
      );
      out.server = {
        monthUsd: usd(await spentThisMonth()),
        monthlyLimitUsd: ai.monthlyUsd,
        memberDailyLimitUsd: ai.memberDailyUsd,
        people: rows.map((r) => ({ name: r.name, todayUsd: usd(Number(r.today)), monthUsd: usd(Number(r.month)), requests: Number(r.requests) })),
      };
    }
    return c.json(out);
  });

  const relay = new Hono();
  relay.post("/v1/messages", async (c) => {
    // The browser SDK sends the Aevora session where a provider key would go.
    const token = [c.req.header("x-api-key"), bearer(c)].find((t) => t?.startsWith("aev_"));
    const user = await resolveSession(db, token);
    if (!user) return anthropicError(c, 401, "authentication_error", "Sign in to Aevora to use Aevora AI.");
    if (!enabled()) return anthropicError(c, 503, "api_error", "Aevora AI isn't set up on this server yet. Its owner needs to add an AI key.");

    const body = (await c.req.json().catch(() => null)) as Record<string, unknown> | null;
    if (!body || !Array.isArray(body.messages)) return anthropicError(c, 400, "invalid_request_error", "messages is required");
    if (body.stream) return anthropicError(c, 400, "invalid_request_error", "Streaming isn't available on Aevora AI yet.");
    const tools = Array.isArray(body.tools) ? body.tools : [];
    if (tools.some((t) => t && typeof t === "object" && "type" in t && (t as { type?: string }).type !== "custom")) {
      return anthropicError(c, 400, "invalid_request_error", "Aevora AI accepts only your own (custom) tools.");
    }

    // Budgets are checked before spending anything.
    if ((await spentToday(user.userId)) >= dailyLimit(user)) {
      return anthropicError(c, 429, "rate_limit_error", "You've used today's Aevora AI allowance. It resets at midnight UTC.");
    }
    if ((await spentThisMonth()) >= ai.monthlyUsd * 1_000_000) {
      return anthropicError(c, 429, "rate_limit_error", "This Aevora server has reached its AI budget for the month. Its owner can raise it.");
    }

    const model = body.model === "aevora-fast" ? ai.fastModel : ai.smartModel;
    const request: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(body)) if (ALLOWED_FIELDS.has(k)) request[k] = v;
    request.model = model;
    request.max_tokens = Math.min(MAX_OUTPUT_TOKENS, Math.max(1, Number(body.max_tokens) || MAX_OUTPUT_TOKENS));
    const headers: Record<string, string> = {
      "content-type": "application/json",
      "anthropic-version": c.req.header("anthropic-version") ?? "2023-06-01",
      "x-api-key": ai.anthropicKey!,
    };
    if (FALLBACK_MODELS.has(model)) {
      request.fallbacks = "default";
      headers["anthropic-beta"] = "server-side-fallback-2026-07-01";
    }

    const upstream = await fetch(`${config.upstream.anthropic.replace(/\/+$/, "")}/v1/messages`, {
      method: "POST",
      headers,
      body: JSON.stringify(request),
    }).catch(() => null);
    if (!upstream) return anthropicError(c, 502, "api_error", "Can't reach the AI provider right now.");

    const text = await upstream.text();
    if (upstream.ok) {
      let msg: { model?: string; usage?: Usage } | null = null;
      try {
        msg = JSON.parse(text) as { model?: string; usage?: Usage };
      } catch {
        console.warn("[aevora] AI response wasn't JSON; usage not metered");
      }
      if (msg?.usage) {
        const served = typeof msg.model === "string" ? msg.model : model;
        // Metering failures must be visible: they would let spend go uncounted.
        await record(user.userId, msg.usage, costMicros(served, msg.usage)).catch((err) =>
          console.error("[aevora] failed to record AI usage", err),
        );
      }
    }
    return new Response(text, { status: upstream.status, headers: { "content-type": upstream.headers.get("content-type") ?? "application/json" } });
  });

  return { status, relay };
}
