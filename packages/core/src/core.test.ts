import { describe, expect, it } from "vitest";
import {
  DEFAULT_THEME, sanitizeTheme, normalizeColor, themeToCssVars,
  sanitizeWidget, parseToolCall, parseLocalIntent,
  seedTree, listDir, writeFile, removePath, resolvePath, uniqueFilePath,
} from "./index.js";

describe("theme", () => {
  it("normalizes colors and rejects CSS injection", () => {
    expect(normalizeColor("#ABC")).toBe("#aabbcc");
    expect(normalizeColor("red")).toBe("#e5484d");
    expect(normalizeColor("url(javascript:alert(1))")).toBeNull();
    expect(normalizeColor("#fff; background: red")).toBeNull();
  });

  it("keeps base values for invalid fields and clamps numbers", () => {
    const t = sanitizeTheme({ accent: "nope", radius: 999, glass: -4, mode: "neon", wallpaper: ["#000", "bad"] });
    expect(t.accent).toBe(DEFAULT_THEME.accent);
    expect(t.radius).toBe(28);
    expect(t.glass).toBe(0.3);
    expect(t.mode).toBe(DEFAULT_THEME.mode);
    expect(t.wallpaper).toEqual(["#000000"]);
  });

  it("produces CSS variables", () => {
    const vars = themeToCssVars(DEFAULT_THEME);
    expect(vars["--ae-accent"]).toBe(DEFAULT_THEME.accent);
    expect(vars["--ae-radius"]).toBe("16px");
  });
});

describe("widgets", () => {
  it("drops unknown and malformed blocks", () => {
    const spec = sanitizeWidget({
      title: "Budget",
      blocks: [
        { type: "script", code: "alert(1)" },
        { type: "stat", label: "Spent", value: 120 },
        { type: "bar_chart", data: [{ label: "Mon", value: "3" }, { label: "Tue", value: "x" }] },
        { type: "progress", label: "Goal", value: 250 },
        { type: "clock", timezone: "Not/AZone" },
      ],
    });
    expect(spec?.blocks).toEqual([
      { type: "stat", label: "Spent", value: "120" },
      { type: "bar_chart", data: [{ label: "Mon", value: 3 }] },
      { type: "progress", label: "Goal", value: 100 },
      { type: "clock" },
    ]);
  });

  it("rejects a surface with no valid blocks", () => {
    expect(sanitizeWidget({ title: "x", blocks: [{ type: "nope" }] })).toBeNull();
  });
});

describe("tool calls", () => {
  it("validates app ids", () => {
    expect(parseToolCall("open_app", { app: "notes" })).toEqual({ ok: true, action: { kind: "open_app", app: "notes" } });
    expect(parseToolCall("open_app", { app: "rm -rf" }).ok).toBe(false);
  });

  it("only forwards theme fields that were sent", () => {
    const r = parseToolCall("set_theme", { accent: "#00ff00" });
    expect(r).toEqual({ ok: true, action: { kind: "set_theme", patch: { accent: "#00ff00" } } });
  });

  it("rejects unknown tools", () => {
    expect(parseToolCall("format_disk", {}).ok).toBe(false);
  });
});

describe("local intents", () => {
  it("opens apps in English and Hebrew", () => {
    expect(parseLocalIntent("open notes").actions).toEqual([{ kind: "open_app", app: "notes" }]);
    expect(parseLocalIntent("פתח טרמינל").actions).toEqual([{ kind: "open_app", app: "terminal" }]);
  });

  it("understands themes and timers", () => {
    expect(parseLocalIntent("forest theme").actions[0]).toEqual({ kind: "apply_preset", name: "Forest" });
    expect(parseLocalIntent("ערכת שקיעה").actions[0]).toEqual({ kind: "apply_preset", name: "Sunset" });
    const timer = parseLocalIntent("טיימר 5 דקות").actions[0];
    expect(timer?.kind === "create_surface" && timer.spec.blocks[0]).toMatchObject({ type: "timer", seconds: 300 });
  });

  it("saves notes", () => {
    expect(parseLocalIntent("פתק: לקנות חלב").actions[0]).toMatchObject({ kind: "create_note", body: "לקנות חלב" });
  });

  it("hands unknown requests to a model", () => {
    expect(parseLocalIntent("summarize the history of Rome").understood).toBe(false);
  });
});

describe("vfs", () => {
  it("lists directories implied by paths", () => {
    const tree = seedTree(1);
    expect(listDir(tree, "/").map((e) => `${e.type}:${e.name}`)).toEqual(["dir:Documents", "dir:Notes", "dir:System"]);
  });

  it("writes, removes and resolves", () => {
    let t = writeFile({}, "/a/b.txt", "hi", 1);
    expect(resolvePath("/a", "../a/./b.txt")).toBe("/a/b.txt");
    expect(uniqueFilePath(t, "/a", "b", ".txt")).toBe("/a/b 2.txt");
    t = removePath(t, "/a");
    expect(t).toEqual({});
  });
});
