import { describe, expect, it } from "vitest";
import * as Y from "yjs";
import { seedTree, writeFile, removePath } from "@aevora/core";
import {
  applyFilesDiff, encodeSyncStep1, encodeUpdate, handleMessage, mergeMissingFiles,
  readFiles, readSpaces, readSetting, setText, writeSetting, writeSpaces, hasState,
  readApps, writeApps, readAppData, applyAppDataDiff,
} from "./index.js";

/** Connect two docs in memory through the real wire protocol. */
function link(a: Y.Doc, b: Y.Doc) {
  const deliver = (to: Y.Doc, from: Y.Doc, msg: Uint8Array) => {
    const r = handleMessage(to, msg, "remote");
    if (r.reply) deliver(from, to, r.reply);
  };
  a.on("update", (u: Uint8Array, origin: unknown) => origin !== "remote" && deliver(b, a, encodeUpdate(u)));
  b.on("update", (u: Uint8Array, origin: unknown) => origin !== "remote" && deliver(a, b, encodeUpdate(u)));
  deliver(b, a, encodeSyncStep1(a));
  deliver(a, b, encodeSyncStep1(b));
}

describe("setText", () => {
  it("applies minimal edits", () => {
    const doc = new Y.Doc();
    const t = doc.getText("t");
    t.insert(0, "hello world");
    setText(t, "hello brave world");
    expect(t.toString()).toBe("hello brave world");
    setText(t, "hello");
    expect(t.toString()).toBe("hello");
    setText(t, "שלום hello");
    expect(t.toString()).toBe("שלום hello");
  });
});

describe("files", () => {
  it("round-trips a VFS through the document", () => {
    const doc = new Y.Doc();
    const tree = seedTree(1);
    doc.transact(() => applyFilesDiff(doc, {}, tree));
    expect(readFiles(doc)).toEqual(tree);
    const next = removePath(writeFile(tree, "/Notes/a.md", "x", 2), "/System");
    doc.transact(() => applyFilesDiff(doc, tree, next));
    expect(readFiles(doc)).toEqual(next);
  });

  it("merges concurrent edits to the same note from two devices", () => {
    const base = writeFile({}, "/Notes/list.md", "milk\n", 1);
    const phone = new Y.Doc();
    phone.transact(() => applyFilesDiff(phone, {}, base));
    const laptop = new Y.Doc();
    Y.applyUpdate(laptop, Y.encodeStateAsUpdate(phone));

    // Both edit offline.
    phone.transact(() => applyFilesDiff(phone, base, writeFile(base, "/Notes/list.md", "eggs\nmilk\n", 2)));
    laptop.transact(() => applyFilesDiff(laptop, base, writeFile(base, "/Notes/list.md", "milk\nbread\n", 3)));

    link(phone, laptop);
    const a = readFiles(phone)["/Notes/list.md"]!.content;
    expect(a).toBe(readFiles(laptop)["/Notes/list.md"]!.content);
    expect(a).toContain("eggs");
    expect(a).toContain("bread");
    expect(a).toContain("milk");
  });

  it("merges missing files when a device joins", () => {
    const doc = new Y.Doc();
    doc.transact(() => applyFilesDiff(doc, {}, writeFile({}, "/a.md", "account", 1)));
    const added = mergeMissingFiles(doc, { ...writeFile({}, "/a.md", "device", 5), ...writeFile({}, "/b.md", "new", 5) });
    expect(added).toBe(1);
    expect(readFiles(doc)["/a.md"]!.content).toBe("account");
    expect(readFiles(doc)["/b.md"]!.content).toBe("new");
  });
});

describe("settings and spaces", () => {
  it("syncs between linked docs", () => {
    const a = new Y.Doc();
    const b = new Y.Doc();
    link(a, b);
    expect(hasState(b)).toBe(false);
    a.transact(() => {
      writeSetting(a, "theme", { name: "Forest", accent: "#5fd08a" });
      writeSpaces(a, [{ name: "Work", windows: 2 }]);
    });
    expect(readSetting(b, "theme")).toEqual({ name: "Forest", accent: "#5fd08a" });
    expect(readSpaces(b)).toEqual([{ name: "Work", windows: 2 }]);
    b.transact(() => writeSpaces(b, []));
    expect(readSpaces(a)).toEqual([]);
  });

  it("skips writes that don't change anything", () => {
    const doc = new Y.Doc();
    writeSetting(doc, "ai", { provider: "local" });
    let updates = 0;
    doc.on("update", () => updates++);
    writeSetting(doc, "ai", { provider: "local" });
    expect(updates).toBe(0);
  });
});

describe("apps", () => {
  it("syncs installed apps and merges app data per key", () => {
    const laptop = new Y.Doc();
    const phone = new Y.Doc();
    link(laptop, phone);
    laptop.transact(() => writeApps(laptop, { "dev.aevora.habits": { version: "1.0.0" } }));
    expect(readApps(phone)).toEqual({ "dev.aevora.habits": { version: "1.0.0" } });
    expect(hasState(phone)).toBe(true);

    const base = { "dev.aevora.habits": { theme: "a" } };
    laptop.transact(() => applyAppDataDiff(laptop, {}, base));
    expect(readAppData(phone)).toEqual(base);

    // Each device changes a different key of the same app.
    laptop.transact(() => applyAppDataDiff(laptop, base, { "dev.aevora.habits": { theme: "a", habits: [1] } }));
    phone.transact(() => applyAppDataDiff(phone, base, { "dev.aevora.habits": { theme: "b" } }));
    expect(readAppData(laptop)).toEqual({ "dev.aevora.habits": { theme: "b", habits: [1] } });
    expect(readAppData(phone)).toEqual(readAppData(laptop));

    phone.transact(() => writeApps(phone, {}));
    expect(readApps(laptop)).toEqual({});
  });
});
