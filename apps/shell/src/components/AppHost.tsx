import { useEffect, useMemo, useRef, useState } from "react";
import { completeText } from "@aevora/ai";
import { themeToCssVars, listDir, normalizePath, removePath, writeFile } from "@aevora/core";
import { AppError, SANDBOX, buildSrcdoc, createHostHandler, type HostServices, type ThemeInfo } from "@aevora/sdk";
import { useOS, type InstalledApp } from "../store";
import { verifyInstalled } from "../appsys/install";
import { aiConfigForRequests } from "../system";

const themeInfo = (): ThemeInfo => {
  const t = useOS.getState().theme;
  return { mode: t.mode, vars: themeToCssVars(t) };
};

const randomNonce = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join("");

/** Runs one installed app in a sandboxed iframe and serves its SDK calls. */
export function AppHost({ app, windowId }: { app: InstalledApp; windowId: string }) {
  const frame = useRef<HTMLIFrameElement>(null);
  // The iframe can finish loading before the effect below runs; queue loads until it does.
  const onLoadRef = useRef<(() => void) | null>(null);
  const earlyLoads = useRef(0);
  const [problem, setProblem] = useState<string | null>(null);
  const [verified, setVerified] = useState(false);
  const nonce = useMemo(randomNonce, [app.digest]);
  const srcdoc = useMemo(() => buildSrcdoc(app.manifest, app.html, nonce, themeInfo()), [app.manifest, app.html, nonce]);

  useEffect(() => {
    let cancelled = false;
    void verifyInstalled(app).then((err) => {
      if (cancelled) return;
      if (err) setProblem(err);
      else setVerified(true);
    });
    return () => {
      cancelled = true;
    };
  }, [app]);

  useEffect(() => {
    const iframe = frame.current;
    if (!verified || !iframe) return;
    const id = app.manifest.id;
    const os = () => useOS.getState();

    const services: HostServices = {
      theme: themeInfo,
      storageGet: (k) => os().appData[id]?.[k],
      storageSet: (k, v) => os().setAppData(id, k, v),
      storageRemove: (k) => os().setAppData(id, k, undefined),
      storageKeys: () => Object.keys(os().appData[id] ?? {}),
      storageBytes: () => JSON.stringify(os().appData[id] ?? {}).length,
      filesList: (dir) => listDir(os().vfs, dir).map((e) => ({ name: e.name, path: e.path, type: e.type })),
      filesRead: (path) => os().vfs[normalizePath(path)]?.content ?? null,
      filesWrite: (path, content) => os().setVfs((t) => writeFile(t, path, content)),
      filesRemove: (path) => {
        if (normalizePath(path) === "/") throw new AppError("invalid_params", "Can't remove /");
        os().setVfs((t) => removePath(t, path));
      },
      notify: (message) => os().notify(`${app.manifest.icon} ${app.manifest.name}: ${message}`),
      aiComplete: (prompt, system) => completeText({ config: aiConfigForRequests(), prompt, system }),
      setTitle: (title) => os().updateWindow(windowId, { title: `${app.manifest.name} — ${title}` }),
    };
    const handle = createHostHandler(app.manifest, app.granted, services);

    let port: MessagePort | null = null;
    let loads = 0;
    const onLoad = () => {
      loads++;
      if (loads > 1) {
        // The app navigated its frame away from its own document. Stop it.
        port?.close();
        port = null;
        setProblem("This app tried to leave its sandbox and was stopped.");
        return;
      }
      const channel = new MessageChannel();
      port = channel.port1;
      port.onmessage = async (ev: MessageEvent) => {
        const msg = ev.data as { id?: number; method?: unknown; params?: unknown; shortcut?: unknown };
        if (msg?.shortcut === "intent") {
          useOS.getState().setIntentOpen(true);
          return;
        }
        if (typeof msg?.id !== "number" || typeof msg.method !== "string") return;
        try {
          const result = await handle(msg.method, msg.params);
          port?.postMessage({ id: msg.id, result });
        } catch (err) {
          const e = err instanceof AppError ? err : new AppError("failed", err instanceof Error ? err.message : String(err));
          port?.postMessage({ id: msg.id, error: { code: e.code, message: e.message } });
        }
      };
      iframe.contentWindow?.postMessage({ aevora: "connect", nonce }, "*", [channel.port2]);
    };
    onLoadRef.current = onLoad;
    for (; earlyLoads.current > 0; earlyLoads.current--) onLoad();

    // Live theme changes and synced data changes are pushed to the app.
    const unsubscribe = useOS.subscribe((s, prev) => {
      if (!port) return;
      if (s.theme !== prev.theme) port.postMessage({ event: "theme", data: themeInfo() });
      if (s.appData[id] !== prev.appData[id]) port.postMessage({ event: "storage", data: null });
    });

    return () => {
      onLoadRef.current = null;
      unsubscribe();
      port?.close();
    };
  }, [verified, app, nonce, windowId]);

  if (problem) {
    return (
      <div className="app-problem">
        <div className="app-problem-icon">⛔</div>
        <b>{app.manifest.name} was stopped</b>
        <p className="ae-dim">{problem}</p>
      </div>
    );
  }
  if (!verified) return <div className="app-problem ae-dim">Checking {app.manifest.name}…</div>;

  return (
    <iframe
      ref={frame}
      className="app-frame"
      title={app.manifest.name}
      sandbox={SANDBOX}
      srcDoc={srcdoc}
      referrerPolicy="no-referrer"
      allow=""
      onLoad={() => (onLoadRef.current ? onLoadRef.current() : earlyLoads.current++)}
    />
  );
}
