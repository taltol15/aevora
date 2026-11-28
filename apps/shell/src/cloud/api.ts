/**
 * Client for Aevora Cloud. The cloud is served from the same origin as the
 * OS under /api (in development Vite forwards /api to the cloud server), so
 * there is no cross-origin setup and passkeys bind to the OS's own address.
 */
import { startAuthentication, startRegistration, browserSupportsWebAuthn } from "@simplewebauthn/browser";
import { useEffect, useState } from "react";
import { useOS } from "../store";

export const API_BASE = "/api";

export interface AccountUser {
  id: string;
  name: string;
  role?: "owner" | "member";
}

export interface Device {
  id: string;
  device: string;
  createdAt: string;
  lastSeen: string;
  current: boolean;
}

export class CloudError extends Error {
  constructor(message: string, readonly status: number) {
    super(message);
  }
}

async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
  const token = useOS.getState().account?.token;
  let res: Response;
  try {
    res = await fetch(API_BASE + path, {
      ...init,
      headers: {
        "content-type": "application/json",
        ...(token ? { authorization: `Bearer ${token}` } : {}),
        ...(init.headers as Record<string, string>),
      },
    });
  } catch {
    throw new CloudError("Can't reach Aevora Cloud. Is the server running?", 0);
  }
  const body = (await res.json().catch(() => ({}))) as { error?: string; details?: string[] };
  if (!res.ok) {
    if (res.status === 401 && token) useOS.getState().setAccount(null);
    const details = body.details?.length ? `: ${body.details.join("; ")}` : "";
    throw new CloudError((body.error ?? `Aevora Cloud error ${res.status}`) + details, res.status);
  }
  return body as T;
}

const post = <T>(path: string, body: unknown = {}) => call<T>(path, { method: "POST", body: JSON.stringify(body) });

/** A readable name for this device, e.g. "Chrome on macOS". */
export function deviceName(): string {
  const ua = navigator.userAgent;
  const os = /iPhone/.test(ua) ? "iPhone" : /iPad/.test(ua) ? "iPad" : /Android/.test(ua) ? "Android"
    : /Mac OS X/.test(ua) ? "macOS" : /Windows/.test(ua) ? "Windows" : /CrOS/.test(ua) ? "ChromeOS" : /Linux/.test(ua) ? "Linux" : "Unknown OS";
  const browser = /Edg\//.test(ua) ? "Edge" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "Browser";
  return `${browser} on ${os}`;
}

export const passkeysAvailable = () => typeof window !== "undefined" && window.isSecureContext && browserSupportsWebAuthn();

type Session = { token: string; user: AccountUser };

export async function createAccount(name: string, invite?: string): Promise<Session> {
  const { flowId, options } = await post<{ flowId: string; options: Parameters<typeof startRegistration>[0]["optionsJSON"] }>(
    "/id/register/options",
    { name, ...(invite ? { invite } : {}) },
  );
  const response = await startRegistration({ optionsJSON: options });
  return post<Session>("/id/register/verify", { flowId, response, device: deviceName() });
}

export async function signInWithPasskey(): Promise<Session> {
  const { flowId, options } = await post<{ flowId: string; options: Parameters<typeof startAuthentication>[0]["optionsJSON"] }>(
    "/id/login/options",
  );
  const response = await startAuthentication({ optionsJSON: options });
  return post<Session>("/id/login/verify", { flowId, response, device: deviceName() });
}

export async function addPasskey(): Promise<void> {
  const { flowId, options } = await post<{ flowId: string; options: Parameters<typeof startRegistration>[0]["optionsJSON"] }>(
    "/id/passkeys/options",
  );
  const response = await startRegistration({ optionsJSON: options });
  await post("/id/passkeys/verify", { flowId, response, device: deviceName() });
}

export const createLinkCode = () => post<{ code: string; expiresAt: string }>("/id/link");
export const claimLinkCode = (code: string) => post<Session>("/id/link/claim", { code, device: deviceName() });
export const getMe = () => call<{ user: AccountUser; devices: Device[]; passkeys: { label: string; createdAt: string }[] }>("/id/me");
export const removeDevice = (id: string) => call(`/id/devices/${encodeURIComponent(id)}`, { method: "DELETE" });
export const logout = () => post("/id/logout").catch(() => undefined);

export const listVault = () => call<{ keys: { provider: string; hint: string; updatedAt: string }[] }>("/vault");
export const putVaultKey = (provider: string, apiKey: string) =>
  call<{ hint: string }>(`/vault/${provider}`, { method: "PUT", body: JSON.stringify({ apiKey }) });
export const deleteVaultKey = (provider: string) => call(`/vault/${provider}`, { method: "DELETE" });

/** Turn WebAuthn's DOMExceptions into sentences people can act on. */
export function friendlyError(err: unknown): string {
  if (err instanceof CloudError) return err.message;
  if (err instanceof Error) {
    if (err.name === "NotAllowedError") return "The passkey prompt was closed or timed out.";
    if (err.name === "InvalidStateError") return "This device already has a passkey for this account.";
    if (err.name === "SecurityError") return "Passkeys need a secure address (https or localhost). Use a link code instead.";
    return err.message;
  }
  return String(err);
}

// ── Aevora Store ───────────────────────────────────────────────────────
export interface StoreApp {
  id: string;
  name: string;
  icon: string;
  description: string;
  category: string;
  author: string;
  version: string;
  installs: number;
  official: boolean;
  updatedAt: string;
  permissions: string[];
}

async function publicGet<T>(path: string): Promise<T> {
  let res: Response;
  try {
    res = await fetch(API_BASE + path);
  } catch {
    throw new CloudError("Can't reach the Aevora Store. Is Aevora Cloud running?", 0);
  }
  const body = (await res.json().catch(() => ({}))) as { error?: string };
  if (!res.ok) throw new CloudError(body.error ?? `Store error ${res.status}`, res.status);
  return body as T;
}

export const storeList = (q = "", category = "") =>
  publicGet<{ apps: StoreApp[]; categories: string[] }>(
    `/store/apps?${new URLSearchParams({ ...(q ? { q } : {}), ...(category ? { category } : {}) })}`,
  );
export const storeApp = (id: string) =>
  publicGet<{ app: StoreApp; versions: { version: string; publishedAt: string }[] }>(`/store/apps/${encodeURIComponent(id)}`);
export const storePackage = (id: string) =>
  publicGet<{ package: import("@aevora/sdk").AppPackage; digest: string; signature: string }>(`/store/apps/${encodeURIComponent(id)}/package`);
export const storeKey = () => publicGet<{ publicKey: string }>("/store/key");
export const markInstalled = (id: string) => post(`/store/apps/${encodeURIComponent(id)}/installed`).catch(() => undefined);
export const publishApp = (pkg: unknown) => post<{ id: string; version: string }>("/store/apps", pkg);
export const myApps = () => call<{ apps: StoreApp[] }>("/store/mine");
export const unpublishApp = (id: string) => call(`/store/apps/${encodeURIComponent(id)}`, { method: "DELETE" });

// ── Aevora AI ──────────────────────────────────────────────────────────
export interface AevoraAIStatus {
  enabled: boolean;
  models: { fast: string; smart: string };
  usage?: { todayUsd: number; dailyLimitUsd: number };
  server?: {
    monthUsd: number;
    monthlyLimitUsd: number;
    memberDailyLimitUsd: number;
    people: { name: string; todayUsd: number; monthUsd: number; requests: number }[];
  };
}

export const aevoraAIStatus = () => call<AevoraAIStatus>("/aevora-ai/status");

/** Live status for settings screens; refreshes every 30 seconds while shown. */
export function useAevoraAIStatus(): AevoraAIStatus | null {
  const account = useOS((s) => s.account);
  const [status, setStatus] = useState<AevoraAIStatus | null>(null);
  useEffect(() => {
    let alive = true;
    const load = () => aevoraAIStatus().then((s) => alive && setStatus(s)).catch(() => alive && setStatus(null));
    void load();
    const t = setInterval(load, 30_000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, [account?.token]);
  return status;
}

// ── Invites ────────────────────────────────────────────────────────────
export const signUpRules = () => call<{ inviteRequired: boolean }>("/id/config");
export const createInvite = () => post<{ code: string; expiresAt: string }>("/id/invites");
