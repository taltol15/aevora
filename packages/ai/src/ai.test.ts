import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_THEME, type SystemAction, type SystemContext } from "@aevora/core";
import { runIntent } from "./index.js";

const context: SystemContext = {
  now: "2026-11-27T10:00:00Z",
  device: "desktop",
  theme: DEFAULT_THEME,
  presets: ["Aurora"],
  windows: [],
  installedApps: [{ id: "dev.aevora.calculator", name: "Calculator", description: "" }],
  spaces: [],
  activeSpace: null,
  notes: [],
};

afterEach(() => vi.unstubAllGlobals());

describe("runIntent", () => {
  it("runs the local engine offline", async () => {
    const done: SystemAction[] = [];
    const r = await runIntent({
      config: { provider: "local" },
      input: "open notes",
      context,
      execute: (a) => (done.push(a), "ok"),
    });
    expect(done).toEqual([{ kind: "open_app", app: "notes" }]);
    expect(r.provider).toBe("local");
  });

  it("opens installed apps by name offline", async () => {
    const done: SystemAction[] = [];
    await runIntent({ config: { provider: "local" }, input: "open calculator", context, execute: (a) => (done.push(a), "ok") });
    expect(done).toEqual([{ kind: "open_app", app: "dev.aevora.calculator" }]);
  });

  it("drives an OpenAI-compatible tool loop and validates calls", async () => {
    const responses = [
      {
        choices: [{
          finish_reason: "tool_calls",
          message: {
            content: null,
            tool_calls: [
              { id: "1", type: "function", function: { name: "set_theme", arguments: '{"accent":"#112233"}' } },
              { id: "2", type: "function", function: { name: "open_app", arguments: '{"app":"../../etc"}' } },
            ],
          },
        }],
      },
      { choices: [{ finish_reason: "stop", message: { content: "Restyled.", tool_calls: [] } }] },
    ];
    const bodies: unknown[] = [];
    vi.stubGlobal("fetch", vi.fn(async (_url: string, init: RequestInit) => {
      bodies.push(JSON.parse(String(init.body)));
      return new Response(JSON.stringify(responses.shift()), { status: 200 });
    }));

    const done: SystemAction[] = [];
    const r = await runIntent({
      config: { provider: "ollama" },
      input: "make it blue",
      context,
      execute: (a) => (done.push(a), "applied"),
    });

    expect(done).toEqual([{ kind: "set_theme", patch: { accent: "#112233" } }]);
    expect(r).toMatchObject({ reply: "Restyled.", actionCount: 1, provider: "ollama" });
    const second = bodies[1] as { messages: { role: string; content: string }[] };
    expect(second.messages.at(-1)).toMatchObject({ role: "tool", content: expect.stringContaining("Unknown app") });
  });

  it("falls back to the local engine when the provider is unreachable", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => { throw new TypeError("network"); }));
    const done: SystemAction[] = [];
    const r = await runIntent({
      config: { provider: "openai", apiKey: "sk-test" },
      input: "פתח הגדרות",
      context,
      execute: (a) => (done.push(a), "ok"),
    });
    expect(done).toEqual([{ kind: "open_app", app: "settings" }]);
    expect(r.provider).toBe("local");
    expect(r.fallbackReason).toMatch(/reach/);
  });

  it("asks for a key before calling Anthropic", async () => {
    const r = await runIntent({ config: { provider: "anthropic" }, input: "write a poem", context, execute: () => "" });
    expect(r.reply).toMatch(/API key/);
  });
});
