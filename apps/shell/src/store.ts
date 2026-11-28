import { create } from "zustand";
import { createJSONStorage, persist, type StateStorage } from "zustand/middleware";
import {
  BUILTIN_APPS, DEFAULT_THEME, THEME_PRESETS, sanitizeTheme, seedTree,
  type AppId, type Theme, type VfsTree, type WidgetSpec,
} from "@aevora/core";
import type { ProviderConfig, Turn } from "@aevora/ai";
import type { AnyPermission, AppManifest } from "@aevora/sdk";

export type WindowApp = AppId | "surface" | "app";

export interface InstalledApp {
  manifest: AppManifest;
  html: string;
  digest: string;
  /** Store signature (absent for sideloaded apps). */
  signature?: string;
  source: "store" | "sideload";
  /** Permissions the user approved. */
  granted: AnyPermission[];
  installedAt: number;
}

/** Per-app key/value data (aevora.storage), synced. */
export type AppData = Record<string, Record<string, unknown>>;

export interface WindowState {
  id: string;
  app: WindowApp;
  title: string;
  icon: string;
  x: number;
  y: number;
  w: number;
  h: number;
  z: number;
  minimized: boolean;
  maximized: boolean;
  surface?: WidgetSpec;
  /** App-specific launch argument (e.g. a file path for Notes). */
  arg?: string;
}

export interface Space {
  name: string;
  theme: Theme;
  windows: WindowState[];
}

export interface Account {
  token: string;
  user: { id: string; name: string; role?: "owner" | "member" };
}

export type SyncStatus = "signed-out" | "connecting" | "syncing" | "synced" | "offline" | "error";

export interface Toast {
  id: string;
  message: string;
}

interface OSState {
  theme: Theme;
  windows: WindowState[];
  focusedId: string | null;
  zCounter: number;
  vfs: VfsTree;
  spaces: Space[];
  activeSpace: string | null;
  ai: ProviderConfig;
  history: Turn[];
  toasts: Toast[];
  intentOpen: boolean;
  booted: boolean;
  account: Account | null;
  syncStatus: SyncStatus;
  installed: Record<string, InstalledApp>;
  appData: AppData;
  /** The Store's signing key as first seen on this device (not synced). */
  trustedStoreKey: string | null;

  setTheme: (patch: Partial<Theme>) => void;
  applyPreset: (name: string) => boolean;
  openWindow: (app: WindowApp, opts?: Partial<WindowState>) => string;
  focusWindow: (id: string) => void;
  closeWindow: (id: string) => void;
  updateWindow: (id: string, patch: Partial<WindowState>) => void;
  arrange: (layout: "tile" | "cascade") => void;
  setVfs: (fn: (t: VfsTree) => VfsTree) => void;
  saveSpace: (name: string) => void;
  switchSpace: (name: string) => boolean;
  deleteSpace: (name: string) => void;
  setAI: (patch: Partial<ProviderConfig>) => void;
  pushHistory: (turns: Turn[]) => void;
  clearHistory: () => void;
  notify: (message: string) => void;
  dismissToast: (id: string) => void;
  setIntentOpen: (open: boolean) => void;
  setBooted: () => void;
  setAccount: (account: Account | null) => void;
  setSyncStatus: (status: SyncStatus) => void;
  installApp: (app: InstalledApp) => void;
  uninstallApp: (id: string) => void;
  setAppData: (appId: string, key: string, value: unknown) => void;
  setTrustedStoreKey: (key: string | null) => void;
}

const uid = () => Math.random().toString(36).slice(2, 10);

/** localStorage can be missing or throw (private mode, blocked storage). */
const safeStorage: StateStorage = {
  getItem: (k) => { try { return localStorage.getItem(k); } catch { return null; } },
  setItem: (k, v) => { try { localStorage.setItem(k, v); } catch { /* storage unavailable */ } },
  removeItem: (k) => { try { localStorage.removeItem(k); } catch { /* storage unavailable */ } },
};

const APP_SIZES: Partial<Record<WindowApp, [number, number]>> = {
  welcome: [620, 520],
  notes: [760, 520],
  files: [700, 480],
  terminal: [680, 420],
  settings: [720, 560],
  store: [860, 600],
  surface: [460, 580],
};

function viewport() {
  if (typeof window === "undefined") return { vw: 1280, vh: 800 };
  return { vw: window.innerWidth, vh: window.innerHeight };
}

export const TOPBAR_H = 48;
export const DOCK_SPACE = 92;

export const useOS = create<OSState>()(
  persist(
    (set, get) => ({
      theme: DEFAULT_THEME,
      windows: [],
      focusedId: null,
      zCounter: 10,
      vfs: seedTree(),
      spaces: [],
      activeSpace: null,
      ai: { provider: "local", effort: "low" },
      history: [],
      toasts: [],
      intentOpen: false,
      booted: false,
      account: null,
      syncStatus: "signed-out",
      installed: {},
      appData: {},
      trustedStoreKey: null,

      setTheme: (patch) => set((s) => ({ theme: sanitizeTheme(patch, s.theme) })),

      applyPreset: (name) => {
        const preset = THEME_PRESETS.find((p) => p.name.toLowerCase() === name.toLowerCase());
        if (!preset) return false;
        set({ theme: { ...preset } });
        return true;
      },

      openWindow: (app, opts = {}) => {
        const s = get();
        // Apps are single-instance. Notes opens one window per file; the Store
        // reuses its window and just takes the new search.
        const existing =
          app === "app"
            ? s.windows.find((w) => w.app === "app" && w.arg === opts.arg)
            : app === "surface" || (app === "notes" && opts.arg)
              ? undefined
              : s.windows.find((w) => w.app === app);
        if (existing) {
          get().focusWindow(existing.id);
          get().updateWindow(existing.id, { minimized: false, ...(app === "store" && opts.arg !== undefined ? { arg: opts.arg } : {}) });
          return existing.id;
        }
        const meta = BUILTIN_APPS.find((a) => a.id === app);
        const installedApp = app === "app" && opts.arg ? s.installed[opts.arg] : undefined;
        const [dw, dh] = installedApp
          ? [installedApp.manifest.window?.width ?? 520, installedApp.manifest.window?.height ?? 420]
          : (APP_SIZES[app] ?? [600, 440]);
        const { vw, vh } = viewport();
        const w = Math.min(dw, vw - 40);
        const h = Math.min(dh, vh - TOPBAR_H - DOCK_SPACE - 20);
        const n = s.windows.length;
        const x = Math.max(10, Math.round((vw - w) / 2 + ((n % 6) - 2.5) * 28));
        const y = Math.max(TOPBAR_H + 10, Math.round(TOPBAR_H + (vh - TOPBAR_H - DOCK_SPACE - h) / 2 + ((n % 6) - 2.5) * 24));
        const id = uid();
        const z = s.zCounter + 1;
        const win: WindowState = {
          id, app,
          title: opts.surface?.title ?? installedApp?.manifest.name ?? meta?.name ?? "Window",
          icon: opts.surface?.icon ?? installedApp?.manifest.icon ?? meta?.icon ?? "✦",
          x, y, w, h, z,
          minimized: false, maximized: false,
          ...opts,
        };
        set({ windows: [...s.windows, win], focusedId: id, zCounter: z });
        return id;
      },

      focusWindow: (id) =>
        set((s) => {
          const z = s.zCounter + 1;
          return {
            focusedId: id,
            zCounter: z,
            windows: s.windows.map((w) => (w.id === id ? { ...w, z, minimized: false } : w)),
          };
        }),

      closeWindow: (id) =>
        set((s) => {
          const windows = s.windows.filter((w) => w.id !== id);
          const top = windows.filter((w) => !w.minimized).sort((a, b) => b.z - a.z)[0];
          return { windows, focusedId: s.focusedId === id ? (top?.id ?? null) : s.focusedId };
        }),

      updateWindow: (id, patch) =>
        set((s) => ({ windows: s.windows.map((w) => (w.id === id ? { ...w, ...patch } : w)) })),

      arrange: (layout) =>
        set((s) => {
          const { vw, vh } = viewport();
          const visible = s.windows.filter((w) => !w.minimized);
          if (!visible.length) return {};
          const top = TOPBAR_H + 10;
          const availH = vh - top - DOCK_SPACE;
          if (layout === "cascade") {
            return {
              windows: s.windows.map((w) => {
                const i = visible.findIndex((v) => v.id === w.id);
                return i < 0 ? w : { ...w, maximized: false, x: 40 + i * 32, y: top + i * 28 };
              }),
            };
          }
          const cols = Math.ceil(Math.sqrt(visible.length));
          const rows = Math.ceil(visible.length / cols);
          const gap = 10;
          const cw = (vw - gap * (cols + 1)) / cols;
          const ch = (availH - gap * (rows - 1)) / rows;
          return {
            windows: s.windows.map((w) => {
              const i = visible.findIndex((v) => v.id === w.id);
              if (i < 0) return w;
              const c = i % cols;
              const r = Math.floor(i / cols);
              return {
                ...w, maximized: false,
                x: Math.round(gap + c * (cw + gap)), y: Math.round(top + r * (ch + gap)),
                w: Math.round(cw), h: Math.round(ch),
              };
            }),
          };
        }),

      setVfs: (fn) => set((s) => ({ vfs: fn(s.vfs) })),

      saveSpace: (name) =>
        set((s) => {
          const space: Space = { name, theme: s.theme, windows: s.windows.map((w) => ({ ...w })) };
          const others = s.spaces.filter((sp) => sp.name.toLowerCase() !== name.toLowerCase());
          return { spaces: [...others, space], activeSpace: name };
        }),

      switchSpace: (name) => {
        const space = get().spaces.find((sp) => sp.name.toLowerCase() === name.toLowerCase());
        if (!space) return false;
        const maxZ = Math.max(10, ...space.windows.map((w) => w.z));
        set({
          theme: space.theme,
          windows: space.windows.map((w) => ({ ...w })),
          activeSpace: space.name,
          zCounter: maxZ,
          focusedId: [...space.windows].sort((a, b) => b.z - a.z)[0]?.id ?? null,
        });
        return true;
      },

      deleteSpace: (name) =>
        set((s) => ({
          spaces: s.spaces.filter((sp) => sp.name !== name),
          activeSpace: s.activeSpace === name ? null : s.activeSpace,
        })),

      setAI: (patch) => set((s) => ({ ai: { ...s.ai, ...patch } })),

      pushHistory: (turns) => set((s) => ({ history: [...s.history, ...turns].slice(-12) })),
      clearHistory: () => set({ history: [] }),

      notify: (message) => {
        const id = uid();
        set((s) => ({ toasts: [...s.toasts, { id, message }].slice(-4) }));
        setTimeout(() => get().dismissToast(id), 4200);
      },
      dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

      setIntentOpen: (open) => set({ intentOpen: open }),
      setBooted: () => set({ booted: true }),
      setAccount: (account) => set({ account, ...(account ? {} : { syncStatus: "signed-out" as const }) }),
      setSyncStatus: (syncStatus) => set({ syncStatus }),
      installApp: (app) => set((s) => ({ installed: { ...s.installed, [app.manifest.id]: app } })),
      uninstallApp: (id) =>
        set((s) => {
          const installed = { ...s.installed };
          delete installed[id];
          const appData = { ...s.appData };
          delete appData[id];
          return { installed, appData, windows: s.windows.filter((w) => !(w.app === "app" && w.arg === id)) };
        }),
      setAppData: (appId, key, value) =>
        set((s) => {
          const current = { ...(s.appData[appId] ?? {}) };
          if (value === undefined) delete current[key];
          else current[key] = value;
          return { appData: { ...s.appData, [appId]: current } };
        }),
      setTrustedStoreKey: (trustedStoreKey) => set({ trustedStoreKey }),
    }),
    {
      name: "aevora-os",
      version: 1,
      storage: createJSONStorage(() => safeStorage),
      partialize: (s) => ({
        theme: s.theme,
        windows: s.windows,
        zCounter: s.zCounter,
        vfs: s.vfs,
        spaces: s.spaces,
        activeSpace: s.activeSpace,
        ai: s.ai,
        history: s.history,
        booted: s.booted,
        account: s.account,
        installed: s.installed,
        appData: s.appData,
        trustedStoreKey: s.trustedStoreKey,
      }),
    },
  ),
);
