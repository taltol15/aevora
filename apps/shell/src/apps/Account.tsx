import { useCallback, useEffect, useState } from "react";
import {
  addPasskey, aevoraAIStatus, claimLinkCode, createAccount, createInvite, createLinkCode, friendlyError, getMe, logout,
  passkeysAvailable, removeDevice, signInWithPasskey, signUpRules, type Device,
} from "../cloud/api";
import { forgetSyncedCopy } from "../cloud/sync";
import { useOS, type SyncStatus } from "../store";

export const SYNC_LABELS: Record<SyncStatus, string> = {
  "signed-out": "Not signed in",
  connecting: "Connecting…",
  syncing: "Syncing…",
  synced: "Synced",
  offline: "Offline. Changes are saved and will sync later",
  error: "Sync error",
};

export function AccountSettings() {
  const account = useOS((s) => s.account);
  return (
    <div className="settings-section">
      <h2>Aevora ID</h2>
      {account ? <SignedIn /> : <SignedOut />}
    </div>
  );
}

function SignedOut() {
  const setAccount = useOS((s) => s.setAccount);
  const [name, setName] = useState("");
  const [code, setCode] = useState("");
  const [invite, setInvite] = useState("");
  const [inviteRequired, setInviteRequired] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const canPasskey = passkeysAvailable();

  useEffect(() => {
    signUpRules().then((r) => setInviteRequired(r.inviteRequired)).catch(() => undefined);
  }, []);

  const run = async (what: string, fn: () => Promise<{ token: string; user: { id: string; name: string } }>) => {
    setBusy(what);
    setError(null);
    try {
      const session = await fn();
      setAccount({ token: session.token, user: session.user });
      useOS.getState().notify(`Welcome, ${session.user.name}. Your space now syncs.`);
      // Turn on Aevora AI for people still on the on-device engine, if this server offers it.
      void aevoraAIStatus()
        .then((st) => {
          if (st.enabled && useOS.getState().ai.provider === "local") useOS.getState().setAI({ provider: "aevora", model: undefined });
        })
        .catch(() => undefined);
    } catch (err) {
      setError(friendlyError(err));
    } finally {
      setBusy(null);
    }
  };

  return (
    <>
      <p className="ae-dim">
        One identity for all your devices. Sign in and your files, look, spaces and AI preferences follow you.
        No passwords: Aevora uses passkeys (your fingerprint, face or device PIN).
      </p>

      <div className="account-cards">
        <form
          className="account-card"
          onSubmit={(e) => {
            e.preventDefault();
            if (name.trim()) void run("create", () => createAccount(name.trim(), inviteRequired ? invite.trim() : undefined));
          }}
        >
          <b>New here?</b>
          <label className="stack">
            <span className="ae-dim">Your name</span>
            <input id="account-name" dir="auto" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Tal" disabled={!canPasskey} />
          </label>
          {inviteRequired && (
            <label className="stack">
              <span className="ae-dim">Invite code (this Aevora is invite-only)</span>
              <input
                id="invite-code"
                className="code-input"
                value={invite}
                onChange={(e) => setInvite(e.target.value.toUpperCase())}
                placeholder="XXXX-XXXX"
                maxLength={9}
                spellCheck={false}
              />
            </label>
          )}
          <button
            className="ae-btn primary"
            type="submit"
            disabled={!canPasskey || !name.trim() || !!busy || (inviteRequired && invite.replace(/[^A-Z0-9]/gi, "").length < 8)}
          >
            {busy === "create" ? "Waiting for passkey…" : "Create Aevora ID"}
          </button>
        </form>

        <div className="account-card">
          <b>Have an Aevora ID?</b>
          <span className="ae-dim">Use the passkey saved on this device or your phone.</span>
          <button className="ae-btn primary" disabled={!canPasskey || !!busy} onClick={() => void run("signin", signInWithPasskey)}>
            {busy === "signin" ? "Waiting for passkey…" : "Sign in with passkey"}
          </button>
        </div>

        <form
          className="account-card"
          onSubmit={(e) => {
            e.preventDefault();
            if (code.trim()) void run("link", () => claimLinkCode(code.trim()));
          }}
        >
          <b>Link this device</b>
          <span className="ae-dim">On a signed-in device: Settings → Account → Link a device. Enter the code here.</span>
          <input
            id="link-code"
            className="code-input"
            value={code}
            onChange={(e) => setCode(e.target.value.toUpperCase())}
            placeholder="XXXX-XXXX"
            maxLength={9}
            autoCapitalize="characters"
            spellCheck={false}
          />
          <button className="ae-btn" type="submit" disabled={code.replace(/[^A-Z0-9]/gi, "").length < 8 || !!busy}>
            {busy === "link" ? "Linking…" : "Link device"}
          </button>
        </form>
      </div>

      {!canPasskey && (
        <p className="notice">
          Passkeys need a secure address (https or localhost), and this page isn't one. You can still link this device with a code.
        </p>
      )}
      {error && <p className="notice error">{error}</p>}
    </>
  );
}

function SignedIn() {
  const account = useOS((s) => s.account)!;
  const status = useOS((s) => s.syncStatus);
  const setAccount = useOS((s) => s.setAccount);
  const [devices, setDevices] = useState<Device[]>([]);
  const [passkeys, setPasskeys] = useState<{ label: string; createdAt: string }[]>([]);
  const [link, setLink] = useState<{ code: string; expiresAt: string } | null>(null);
  const [now, setNow] = useState(Date.now());
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [forget, setForget] = useState(false);
  const [role, setRole] = useState<"owner" | "member" | undefined>(account.user.role);
  const [invite, setInvite] = useState<{ code: string; expiresAt: string } | null>(null);

  const refresh = useCallback(async () => {
    try {
      const me = await getMe();
      setRole(me.user.role);
      setDevices(me.devices);
      setPasskeys(me.passkeys);
    } catch (err) {
      setError(friendlyError(err));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (!link) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [link]);

  const secondsLeft = link ? Math.max(0, Math.round((Date.parse(link.expiresAt) - now) / 1000)) : 0;

  const act = async (fn: () => Promise<unknown>, done?: string) => {
    setError(null);
    setInfo(null);
    try {
      await fn();
      if (done) setInfo(done);
      await refresh();
    } catch (err) {
      setError(friendlyError(err));
    }
  };

  return (
    <>
      <div className="account-header">
        <div className="avatar" aria-hidden>{account.user.name.slice(0, 1).toUpperCase()}</div>
        <div>
          <b dir="auto">{account.user.name}</b> {role === "owner" && <span className="role-badge">Owner</span>}
          <div className={`sync-line sync-${status}`}>
            <span className="sync-dot" /> {SYNC_LABELS[status]}
          </div>
        </div>
      </div>

      <div className="account-cards">
        <div className="account-card">
          <b>Link a device</b>
          <span className="ae-dim">Show a one-time code, then enter it on your other device under Settings → Account.</span>
          {link && secondsLeft > 0 ? (
            <>
              <div className="link-code" aria-live="polite">{link.code}</div>
              <span className="ae-dim">Expires in {Math.floor(secondsLeft / 60)}:{String(secondsLeft % 60).padStart(2, "0")}</span>
            </>
          ) : (
            <button className="ae-btn primary" onClick={() => void act(async () => setLink(await createLinkCode()))}>
              Show link code
            </button>
          )}
        </div>

        {role === "owner" && (
          <div className="account-card">
            <b>Invite someone</b>
            <span className="ae-dim">You own this Aevora. Sign-up is invite-only, and each code works once, for 7 days.</span>
            {invite ? (
              <>
                <div className="link-code">{invite.code}</div>
                <span className="ae-dim">Send it to them. They enter it under Settings → Account → New here?</span>
              </>
            ) : (
              <button className="ae-btn primary" onClick={() => void act(async () => setInvite(await createInvite()))}>Create invite code</button>
            )}
          </div>
        )}

        <div className="account-card">
          <b>Passkeys</b>
          <span className="ae-dim">
            {passkeys.length
              ? `${passkeys.length} passkey${passkeys.length === 1 ? "" : "s"}: ${passkeys.map((p) => p.label).join(", ")}`
              : "This account has no passkey yet. It was linked with a code."}
          </span>
          <button className="ae-btn" disabled={!passkeysAvailable()} onClick={() => void act(addPasskey, "Passkey added to this device.")}>
            Add a passkey on this device
          </button>
        </div>
      </div>

      <div className="settings-subhead">Signed-in devices</div>
      <div className="space-list">
        {devices.map((d) => (
          <div key={d.id} className={`space-row ${d.current ? "is-active" : ""}`}>
            <span className="device-icon" aria-hidden>{/iPhone|Android/.test(d.device) ? "📱" : "💻"}</span>
            <b>{d.device}</b>
            <span className="ae-dim">{d.current ? "This device" : `Last active ${new Date(d.lastSeen).toLocaleString()}`}</span>
            <div className="ae-topbar-spacer" />
            {!d.current && (
              <button className="ae-btn danger" onClick={() => void act(() => removeDevice(d.id), `Signed out ${d.device}.`)}>
                Sign out
              </button>
            )}
          </div>
        ))}
      </div>

      <div className="signout-row">
        <label className="check">
          <input type="checkbox" checked={forget} onChange={(e) => setForget(e.target.checked)} />
          <span>Also remove this account's synced copy from this device</span>
        </label>
        <button
          className="ae-btn danger"
          onClick={async () => {
            await logout();
            if (forget) await forgetSyncedCopy();
            setAccount(null);
          }}
        >
          Sign out of this device
        </button>
      </div>

      {info && <p className="notice">{info}</p>}
      {error && <p className="notice error">{error}</p>}
    </>
  );
}
