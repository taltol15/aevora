/**
 * Aevora Sync, client side.
 *
 * The OS state (files, theme, spaces, AI preferences) mirrors a Yjs document.
 * The document is kept on this device (IndexedDB) so changes made offline are
 * never lost, and is synced with Aevora Cloud over a WebSocket whenever there
 * is a connection. Yjs merges changes from all devices without conflicts.
 */
import { IndexeddbPersistence } from "y-indexeddb";
import { sanitizeTheme, type Theme } from "@aevora/core";
import type { ProviderConfig } from "@aevora/ai";
import {
  Y, SYNC_FILES_ORIGIN_LOCAL, applyFilesDiff, encodeSyncStep1, encodeUpdate, handleMessage, hasState,
  mergeMissingFiles, readFiles, readSetting, readSpaces, writeSetting, writeSpaces,
  readApps, writeApps, readAppData, applyAppDataDiff,
} from "./sync-shared";
import { useOS, type InstalledApp, type Space } from "../store";
import { API_BASE } from "./api";

const LOCAL = SYNC_FILES_ORIGIN_LOCAL;
const REMOTE = "aevora-remote";
export const SYNC_PROTOCOL = "aevora-sync";

/** AI preferences that follow you between devices. API keys never do. */
type SyncedAI = Pick<ProviderConfig, "provider" | "model" | "baseUrl" | "effort" | "useVault">;
const syncedAI = (ai: ProviderConfig): SyncedAI => ({
  provider: ai.provider,
  model: ai.model,
  baseUrl: ai.baseUrl,
  effort: ai.effort,
  useVault: ai.useVault,
});

export class SyncEngine {
  private doc = new Y.Doc();
  private idb: IndexeddbPersistence | null = null;
  private ws: WebSocket | null = null;
  private bound = false;
  private applyingRemote = false;
  private pullScheduled = false;
  private unsubscribe: (() => void) | null = null;
  private retry = 0;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private stopped = false;

  constructor(
    private userId: string,
    private token: string,
    private onSignedOut: () => void,
  ) {}

  async start() {
    useOS.getState().setSyncStatus("connecting");
    try {
      this.idb = new IndexeddbPersistence(`aevora-sync-${this.userId}`, this.doc);
      await this.idb.whenSynced;
    } catch {
      this.idb = null; // IndexedDB unavailable (private mode): sync still works online.
    }
    if (this.stopped) return;

    // Remote changes → OS state.
    this.doc.on("update", (update: Uint8Array, origin: unknown) => {
      if (origin === REMOTE) {
        if (this.bound) this.schedulePull();
      } else if (this.ws?.readyState === WebSocket.OPEN) {
        this.ws.send(encodeUpdate(update));
      }
    });

    // This device has synced before: its copy of the document is authoritative.
    if (hasState(this.doc)) {
      this.adoptDocument();
      this.bind();
    }
    window.addEventListener("online", this.reconnectNow);
    this.connect();
  }

  stop() {
    this.stopped = true;
    window.removeEventListener("online", this.reconnectNow);
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.unsubscribe?.();
    this.ws?.close();
    void this.idb?.destroy();
    this.doc.destroy();
  }

  /** Remove this account's synced copy from this device. */
  async forgetLocalCopy() {
    await this.idb?.clearData().catch(() => undefined);
  }

  private reconnectNow = () => {
    if (this.ws && this.ws.readyState <= WebSocket.OPEN) return;
    this.retry = 0;
    this.connect();
  };

  private connect() {
    if (this.stopped) return;
    const url = new URL(`${API_BASE}/sync`, location.href);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(url, [SYNC_PROTOCOL, this.token]);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    useOS.getState().setSyncStatus("connecting");

    ws.onopen = () => {
      this.retry = 0;
      useOS.getState().setSyncStatus("syncing");
      ws.send(encodeSyncStep1(this.doc));
    };
    ws.onmessage = (ev) => {
      const { reply, caughtUp } = handleMessage(this.doc, new Uint8Array(ev.data as ArrayBuffer), REMOTE);
      if (reply) ws.send(reply);
      if (caughtUp) {
        if (!this.bound) this.joinAccount();
        // Our own pending changes went out in reply to the server's step 1.
        useOS.getState().setSyncStatus("synced");
      }
    };
    ws.onclose = (ev) => {
      if (this.ws !== ws || this.stopped) return;
      if (ev.code === 4001) {
        this.onSignedOut();
        return;
      }
      useOS.getState().setSyncStatus(navigator.onLine ? "connecting" : "offline");
      const delay = Math.min(30_000, 1000 * 2 ** this.retry++);
      this.retryTimer = setTimeout(() => this.connect(), delay);
    };
  }

  /**
   * First sync on this device. If the account already has state, adopt it and
   * keep any local notes it doesn't have. If the account is new, upload what's
   * on this device.
   */
  private joinAccount() {
    const s = useOS.getState();
    if (hasState(this.doc)) {
      this.doc.transact(() => {
        mergeMissingFiles(this.doc, s.vfs);
        // Keep apps installed on this device that the account doesn't have yet.
        const accountApps = readApps<InstalledApp>(this.doc);
        const missing = Object.fromEntries(Object.entries(s.installed).filter(([id]) => !(id in accountApps)));
        if (Object.keys(missing).length) {
          writeApps(this.doc, { ...accountApps, ...missing });
          const data = Object.fromEntries(Object.entries(s.appData).filter(([id]) => id in missing));
          applyAppDataDiff(this.doc, {}, data);
        }
      }, LOCAL);
      this.adoptDocument();
    } else {
      this.doc.transact(() => {
        applyFilesDiff(this.doc, {}, s.vfs);
        writeSetting(this.doc, "theme", s.theme);
        writeSetting(this.doc, "ai", syncedAI(s.ai));
        writeSpaces(this.doc, s.spaces);
        writeApps(this.doc, s.installed);
        applyAppDataDiff(this.doc, {}, s.appData);
      }, LOCAL);
    }
    this.bind();
  }

  /** OS state ← document. */
  private adoptDocument() {
    const s = useOS.getState();
    const theme = readSetting<Theme>(this.doc, "theme");
    const ai = readSetting<SyncedAI>(this.doc, "ai");
    const spaces = readSpaces<Space>(this.doc);
    const installed = readApps<InstalledApp>(this.doc);
    this.applyingRemote = true;
    try {
      useOS.setState({
        installed,
        appData: readAppData(this.doc),
        // Close windows of apps that were uninstalled on another device.
        windows: s.windows.filter((w) => w.app !== "app" || (w.arg !== undefined && w.arg in installed)),
        vfs: readFiles(this.doc),
        theme: theme ? sanitizeTheme(theme, s.theme) : s.theme,
        spaces,
        activeSpace: spaces.some((sp) => sp.name === s.activeSpace) ? s.activeSpace : null,
        // Keys stay per-device; everything else follows the account.
        ai: ai ? { ...s.ai, ...ai, apiKey: s.ai.provider === ai.provider ? s.ai.apiKey : undefined } : s.ai,
      });
    } finally {
      this.applyingRemote = false;
    }
  }

  private schedulePull() {
    if (this.pullScheduled) return;
    this.pullScheduled = true;
    queueMicrotask(() => {
      this.pullScheduled = false;
      if (!this.stopped) this.adoptDocument();
    });
  }

  /** OS state → document, for every local change from now on. */
  private bind() {
    if (this.bound) return;
    this.bound = true;
    this.unsubscribe = useOS.subscribe((s, prev) => {
      if (this.applyingRemote) return;
      if (
        s.vfs === prev.vfs && s.theme === prev.theme && s.spaces === prev.spaces && s.ai === prev.ai &&
        s.installed === prev.installed && s.appData === prev.appData
      ) return;
      this.doc.transact(() => {
        if (s.vfs !== prev.vfs) applyFilesDiff(this.doc, prev.vfs, s.vfs);
        if (s.theme !== prev.theme) writeSetting(this.doc, "theme", s.theme);
        if (s.spaces !== prev.spaces) writeSpaces(this.doc, s.spaces);
        if (s.ai !== prev.ai) writeSetting(this.doc, "ai", syncedAI(s.ai));
        if (s.installed !== prev.installed) writeApps(this.doc, s.installed);
        if (s.appData !== prev.appData) applyAppDataDiff(this.doc, prev.appData, s.appData);
      }, LOCAL);
    });
  }
}

let engine: SyncEngine | null = null;

/** Start or stop sync to match the signed-in account. Called on boot and on sign-in/out. */
export function syncWithAccount() {
  const account = useOS.getState().account;
  engine?.stop();
  engine = null;
  if (!account) {
    useOS.getState().setSyncStatus("signed-out");
    return;
  }
  engine = new SyncEngine(account.user.id, account.token, () => {
    useOS.getState().notify("This device was signed out of Aevora ID.");
    useOS.getState().setAccount(null);
    syncWithAccount();
  });
  void engine.start();
}

export async function forgetSyncedCopy() {
  await engine?.forgetLocalCopy();
}
