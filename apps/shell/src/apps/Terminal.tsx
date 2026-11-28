import { useEffect, useRef, useState } from "react";
import {
  BUILTIN_APPS, THEME_PRESETS, isAppId, isDir, listDir, removePath, resolvePath, writeFile,
} from "@aevora/core";
import { providerInfo } from "@aevora/ai";
import { useOS } from "../store";
import { submitIntent } from "../system";

interface Line {
  kind: "in" | "out" | "err";
  text: string;
}

const HELP = `Aevora shell — commands:
  help                 this help
  ls [path]            list a directory
  cd <path>            change directory
  pwd                  print working directory
  cat <file>           print a file
  write <file> <text>  write text to a file
  rm <path>            remove a file or folder
  open <app>           open an app (${BUILTIN_APPS.map((a) => a.id).join(", ")})
  theme [preset]       list or apply theme presets
  spaces               list saved spaces
  ask <anything>       send a request to Aevora AI  (shortcut: ? <anything>)
  neofetch             system info
  clear                clear the screen`;

export function TerminalApp() {
  const [lines, setLines] = useState<Line[]>([{ kind: "out", text: "Aevora shell 0.4 — type 'help'." }]);
  const [cwd, setCwd] = useState("/");
  const [input, setInput] = useState("");
  const [hist, setHist] = useState<string[]>([]);
  const [hIdx, setHIdx] = useState(-1);
  const [busy, setBusy] = useState(false);
  const endRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [lines]);

  const print = (text: string, kind: Line["kind"] = "out") => setLines((l) => [...l, { kind, text }]);

  const run = async (raw: string) => {
    const cmdline = raw.trim();
    setLines((l) => [...l, { kind: "in", text: `${cwd} ❯ ${cmdline}` }]);
    if (!cmdline) return;
    setHist((h) => [cmdline, ...h].slice(0, 50));
    setHIdx(-1);

    const os = useOS.getState();
    const [cmd, ...args] = cmdline.startsWith("?") ? ["ask", cmdline.slice(1).trim()] : cmdline.split(/\s+/);
    const arg = args.join(" ");

    switch (cmd) {
      case "help": return print(HELP);
      case "clear": return setLines([]);
      case "pwd": return print(cwd);
      case "ls": {
        const p = resolvePath(cwd, args[0] ?? ".");
        if (!isDir(os.vfs, p)) return print(`ls: not a directory: ${p}`, "err");
        const entries = listDir(os.vfs, p);
        return print(entries.map((e) => (e.type === "dir" ? `${e.name}/` : e.name)).join("\n") || "(empty)");
      }
      case "cd": {
        const p = resolvePath(cwd, args[0] ?? "/");
        if (!isDir(os.vfs, p)) return print(`cd: no such directory: ${p}`, "err");
        return setCwd(p);
      }
      case "cat": {
        const f = os.vfs[resolvePath(cwd, arg)];
        return f ? print(f.content || "(empty file)") : print(`cat: no such file: ${arg}`, "err");
      }
      case "write": {
        const [file, ...rest] = args;
        if (!file) return print("usage: write <file> <text>", "err");
        const p = resolvePath(cwd, file);
        os.setVfs((t) => writeFile(t, p, rest.join(" ") + "\n"));
        return print(`wrote ${p}`);
      }
      case "rm": {
        if (!arg) return print("usage: rm <path>", "err");
        const p = resolvePath(cwd, arg);
        if (p === "/") return print("rm: refusing to remove /", "err");
        os.setVfs((t) => removePath(t, p));
        return print(`removed ${p}`);
      }
      case "open": {
        if (!isAppId(arg)) return print(`open: unknown app '${arg}'`, "err");
        os.openWindow(arg);
        return print(`opened ${arg}`);
      }
      case "theme": {
        if (!arg) return print(THEME_PRESETS.map((p) => `${p.name === os.theme.name ? "*" : " "} ${p.name}`).join("\n"));
        return os.applyPreset(arg) ? print(`theme: ${arg}`) : print(`theme: unknown preset '${arg}'`, "err");
      }
      case "spaces":
        return print(os.spaces.map((s) => `${s.name === os.activeSpace ? "*" : " "} ${s.name}`).join("\n") || "(no spaces yet — ask: save this as my Work space)");
      case "whoami":
        return print("guest (Aevora ID coming soon)");
      case "neofetch": {
        const p = providerInfo(os.ai.provider);
        return print(
          [
            "   ◆◆◆      Aevora OS 0.4 “Intelligence”",
            "  ◆◆ ◆◆     Shell:   web (React)",
            " ◆◆   ◆◆    Theme:   " + os.theme.name + ` (${os.theme.mode})`,
            "  ◆◆ ◆◆     AI:      " + p.name + (os.ai.provider !== "local" ? ` · ${os.ai.model || p.defaultModel}` : ""),
            "   ◆◆◆      Windows: " + os.windows.length + "   Files: " + Object.keys(os.vfs).length,
            "            Device:  " + navigator.userAgent.split(") ")[0]?.split("(")[1],
          ].join("\n"),
        );
      }
      case "ask": {
        if (!arg) return print("usage: ask <anything>", "err");
        setBusy(true);
        try {
          const r = await submitIntent(arg, (e) => {
            if (e.type === "action") print(`  ${e.ok ? "✓" : "✗"} ${e.summary}`, e.ok ? "out" : "err");
          });
          if (r.fallbackReason) print(`(${r.fallbackReason} — answered on-device)`, "err");
          if (r.reply) print(r.reply);
        } finally {
          setBusy(false);
        }
        return;
      }
      default:
        return print(`${cmd}: command not found. Try 'help', or '? ${cmdline}' to ask Aevora.`, "err");
    }
  };

  return (
    <div className="app-terminal" onClick={() => inputRef.current?.focus()}>
      {lines.map((l, i) => (
        <pre key={i} className={`term-${l.kind}`} dir="auto">{l.text}</pre>
      ))}
      <form
        className="term-prompt"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy) return;
          const v = input;
          setInput("");
          void run(v);
        }}
      >
        <span className="term-cwd">{busy ? "…" : `${cwd} ❯`}</span>
        <input
          ref={inputRef}
          value={input}
          dir="auto"
          spellCheck={false}
          autoCapitalize="off"
          aria-label="Terminal input"
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowUp" && hist.length) {
              e.preventDefault();
              const i = Math.min(hist.length - 1, hIdx + 1);
              setHIdx(i);
              setInput(hist[i] ?? "");
            } else if (e.key === "ArrowDown") {
              e.preventDefault();
              const i = Math.max(-1, hIdx - 1);
              setHIdx(i);
              setInput(i < 0 ? "" : (hist[i] ?? ""));
            }
          }}
        />
      </form>
      <div ref={endRef} />
    </div>
  );
}
