import { useCallback, useEffect, useState } from "react";
import { compareVersions, describePermission, type AnyPermission } from "@aevora/sdk";
import { useOS, type InstalledApp } from "../store";
import { friendlyError, myApps, publishApp, storeApp, storeList, unpublishApp, type StoreApp } from "../cloud/api";
import { completeInstall, prepareSideload, prepareStoreInstall, type PendingInstall } from "../appsys/install";

type Tab = "discover" | "installed" | "developer";

const CATEGORY_LABELS: Record<string, string> = {
  productivity: "Productivity", utilities: "Utilities", creativity: "Creativity", learning: "Learning",
  lifestyle: "Lifestyle", developer: "Developer", fun: "Fun",
};

export function StoreApp({ query }: { query?: string }) {
  const [tab, setTab] = useState<Tab>("discover");
  const [search, setSearch] = useState(query ?? "");
  const [detail, setDetail] = useState<string | null>(null);
  const [pending, setPending] = useState<PendingInstall | null>(null);

  useEffect(() => {
    if (query !== undefined) {
      setSearch(query);
      setTab("discover");
      setDetail(null);
    }
  }, [query]);

  return (
    <div className="app-store">
      <header className="store-head">
        <div className="store-tabs" role="tablist">
          {(["discover", "installed", "developer"] as Tab[]).map((t) => (
            <button key={t} role="tab" aria-selected={tab === t} className={tab === t ? "is-active" : ""} onClick={() => { setTab(t); setDetail(null); }}>
              {t === "discover" ? "Discover" : t === "installed" ? "Installed" : "Developer"}
            </button>
          ))}
        </div>
        {tab === "discover" && !detail && (
          <input id="store-search" dir="auto" value={search} placeholder="Search apps…" onChange={(e) => setSearch(e.target.value)} />
        )}
      </header>
      <div className="store-body">
        {detail ? (
          <AppDetail id={detail} onBack={() => setDetail(null)} onInstall={setPending} />
        ) : tab === "discover" ? (
          <Discover search={search} onOpen={setDetail} onInstall={setPending} />
        ) : tab === "installed" ? (
          <Installed />
        ) : (
          <Developer onSideload={setPending} />
        )}
      </div>
      {pending && <Consent pending={pending} onClose={() => setPending(null)} />}
    </div>
  );
}

function useInstallAction(onInstall: (p: PendingInstall) => void) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const start = async (id: string) => {
    setBusy(id);
    setError(null);
    try {
      onInstall(await prepareStoreInstall(id));
    } catch (err) {
      setError(friendlyError(err));
    } finally {
      setBusy(null);
    }
  };
  return { busy, error, start };
}

function InstallButton({ app, onInstall }: { app: StoreApp; onInstall: (p: PendingInstall) => void }) {
  const installed = useOS((s) => s.installed[app.id]);
  const openWindow = useOS((s) => s.openWindow);
  const { busy, error, start } = useInstallAction(onInstall);
  const updatable = installed && compareVersions(app.version, installed.manifest.version) > 0;
  return (
    <span className="install-wrap">
      {installed && !updatable ? (
        <button className="ae-btn" onClick={(e) => { e.stopPropagation(); openWindow("app", { arg: app.id }); }}>Open</button>
      ) : (
        <button className="ae-btn primary" disabled={busy === app.id} onClick={(e) => { e.stopPropagation(); void start(app.id); }}>
          {busy === app.id ? "Checking…" : updatable ? "Update" : "Install"}
        </button>
      )}
      {error && <span className="store-error" role="alert">{error}</span>}
    </span>
  );
}

function Discover({ search, onOpen, onInstall }: { search: string; onOpen: (id: string) => void; onInstall: (p: PendingInstall) => void }) {
  const [category, setCategory] = useState("");
  const [apps, setApps] = useState<StoreApp[] | null>(null);
  const [categories, setCategories] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    const t = setTimeout(() => {
      storeList(search.trim(), category)
        .then((r) => {
          if (!alive) return;
          setApps(r.apps);
          setCategories(r.categories);
          setError(null);
        })
        .catch((err) => alive && setError(friendlyError(err)));
    }, 200);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [search, category]);

  if (error) return <div className="store-empty"><p>{error}</p><p className="ae-dim">Start Aevora Cloud with <code>pnpm dev</code> to browse the Store.</p></div>;
  if (!apps) return <div className="store-empty ae-dim">Loading the Store…</div>;

  return (
    <>
      <div className="store-cats">
        <button className={`ae-chip ${!category ? "is-on" : ""}`} onClick={() => setCategory("")}>All</button>
        {categories.map((c) => (
          <button key={c} className={`ae-chip ${category === c ? "is-on" : ""}`} onClick={() => setCategory(c)}>{CATEGORY_LABELS[c] ?? c}</button>
        ))}
      </div>
      {apps.length === 0 && <div className="store-empty ae-dim">No apps match “{search}”.</div>}
      <div className="store-grid">
        {apps.map((a) => (
          <div key={a.id} className="store-card" role="button" tabIndex={0} onClick={() => onOpen(a.id)} onKeyDown={(e) => e.key === "Enter" && onOpen(a.id)}>
            <div className="store-card-top">
              <span className="store-icon">{a.icon}</span>
              <div className="store-card-title">
                <b dir="auto">{a.name}</b>
                <span className="ae-dim">{a.official ? "◆ Aevora" : a.author}</span>
              </div>
            </div>
            <p className="store-desc ae-dim" dir="auto">{a.description}</p>
            <div className="store-card-foot">
              <span className="ae-dim">{a.permissions.length ? `${a.permissions.length} permission${a.permissions.length > 1 ? "s" : ""}` : "No permissions"}</span>
              <InstallButton app={a} onInstall={onInstall} />
            </div>
          </div>
        ))}
      </div>
    </>
  );
}

function PermissionList({ permissions }: { permissions: string[] }) {
  if (!permissions.length) return <p className="ae-dim">This app needs no permissions. It can't see your data or reach the internet.</p>;
  return (
    <ul className="perm-list">
      {permissions.map((p) => {
        const d = describePermission(p as AnyPermission);
        return (
          <li key={p} className={`perm risk-${d.risk}`}>
            <b>{d.title}</b>
            <span className="ae-dim">{d.detail}</span>
          </li>
        );
      })}
    </ul>
  );
}

function AppDetail({ id, onBack, onInstall }: { id: string; onBack: () => void; onInstall: (p: PendingInstall) => void }) {
  const [data, setData] = useState<Awaited<ReturnType<typeof storeApp>> | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    storeApp(id).then(setData).catch((err) => setError(friendlyError(err)));
  }, [id]);

  return (
    <div className="store-detail">
      <button className="ae-btn" onClick={onBack}>← Back</button>
      {error && <p className="notice error">{error}</p>}
      {data && (
        <>
          <div className="detail-head">
            <span className="store-icon big">{data.app.icon}</span>
            <div>
              <h2 dir="auto">{data.app.name}</h2>
              <div className="ae-dim">{data.app.official ? "◆ Aevora" : data.app.author} · {CATEGORY_LABELS[data.app.category] ?? data.app.category} · v{data.app.version} · {data.app.installs} install{data.app.installs === 1 ? "" : "s"}</div>
            </div>
            <div className="ae-topbar-spacer" />
            <InstallButton app={data.app} onInstall={onInstall} />
          </div>
          <p dir="auto" className="detail-desc">{data.app.description}</p>
          <div className="settings-subhead">What this app can do</div>
          <PermissionList permissions={data.app.permissions} />
          <div className="settings-subhead">Versions</div>
          <ul className="about-list">
            {data.versions.map((v) => <li key={v.version}>{v.version} · {new Date(v.publishedAt).toLocaleDateString()}</li>)}
          </ul>
        </>
      )}
    </div>
  );
}

function Consent({ pending, onClose }: { pending: PendingInstall; onClose: () => void }) {
  const m = pending.pkg.manifest;
  const previous = useOS((s) => s.installed[m.id]);
  const openWindow = useOS((s) => s.openWindow);
  const newPerms = previous ? m.permissions.filter((p) => !previous.manifest.permissions.includes(p)) : m.permissions;

  const install = () => {
    // Keep permissions the user had turned off; grant new ones they just approved.
    const granted = previous
      ? m.permissions.filter((p) => previous.granted.includes(p) || newPerms.includes(p))
      : m.permissions;
    completeInstall(pending, granted);
    useOS.getState().notify(`${m.icon} ${m.name} ${previous ? "updated" : "installed"}.`);
    onClose();
    openWindow("app", { arg: m.id });
  };

  return (
    <div className="consent-backdrop" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="consent" role="dialog" aria-label={`Install ${m.name}`}>
        <div className="detail-head">
          <span className="store-icon big">{m.icon}</span>
          <div>
            <h2 dir="auto">{previous ? `Update ${m.name}` : `Install ${m.name}?`}</h2>
            <div className="ae-dim">{m.author} · v{m.version}</div>
          </div>
        </div>
        {pending.source === "sideload" && (
          <p className="notice error">This app comes from a file, not the Aevora Store. Nobody has checked it. Install it only if you trust where it came from.</p>
        )}
        {previous && newPerms.length === 0 ? (
          <p className="ae-dim">This update asks for no new permissions.</p>
        ) : (
          <>
            <b>{previous ? "This update also asks to:" : "This app will be able to:"}</b>
            <PermissionList permissions={newPerms} />
          </>
        )}
        <p className="ae-dim small">Apps run in a sandbox. They can't see other apps, your other data, or anything the list above doesn't name. You can turn permissions off later in Store → Installed.</p>
        <div className="consent-actions">
          <button className="ae-btn" onClick={onClose}>Cancel</button>
          <button className="ae-btn primary" onClick={install}>{previous ? "Update" : "Install"}</button>
        </div>
      </div>
    </div>
  );
}

function Installed() {
  const installed = useOS((s) => s.installed);
  const apps = Object.values(installed).sort((a, b) => a.manifest.name.localeCompare(b.manifest.name));
  if (!apps.length) return <div className="store-empty ae-dim">No apps installed yet. Find some in Discover.</div>;
  return (
    <div className="installed-list">
      {apps.map((a) => <InstalledRow key={a.manifest.id} app={a} />)}
    </div>
  );
}

function InstalledRow({ app }: { app: InstalledApp }) {
  const openWindow = useOS((s) => s.openWindow);
  const uninstall = useOS((s) => s.uninstallApp);
  const [confirm, setConfirm] = useState(false);
  const m = app.manifest;

  const toggle = (p: AnyPermission, on: boolean) => {
    const granted = on ? [...app.granted, p] : app.granted.filter((g) => g !== p);
    useOS.getState().installApp({ ...app, granted });
  };

  return (
    <div className="installed-row">
      <div className="detail-head">
        <span className="store-icon">{m.icon}</span>
        <div>
          <b dir="auto">{m.name}</b>
          <div className="ae-dim">
            v{m.version} · {app.source === "store" ? "From the Aevora Store" : "Unsigned, installed from a file"}
          </div>
        </div>
        <div className="ae-topbar-spacer" />
        <button className="ae-btn" onClick={() => openWindow("app", { arg: m.id })}>Open</button>
        {confirm ? (
          <>
            <button className="ae-btn danger" onClick={() => uninstall(m.id)}>Remove app and its data</button>
            <button className="ae-btn" onClick={() => setConfirm(false)}>Keep</button>
          </>
        ) : (
          <button className="ae-btn" onClick={() => setConfirm(true)}>Uninstall</button>
        )}
      </div>
      {m.permissions.length > 0 && (
        <div className="perm-toggles">
          {m.permissions.map((p) => (
            <label key={p} className="check">
              <input type="checkbox" checked={app.granted.includes(p)} onChange={(e) => toggle(p, e.target.checked)} />
              <span>{describePermission(p).title}</span>
            </label>
          ))}
          <span className="ae-dim small">Changes apply the next time the app opens.</span>
        </div>
      )}
    </div>
  );
}

function readFileText(file: File): Promise<string> {
  return file.text();
}

function Developer({ onSideload }: { onSideload: (p: PendingInstall) => void }) {
  const account = useOS((s) => s.account);
  const [mine, setMine] = useState<StoreApp[]>([]);
  const [message, setMessage] = useState<{ kind: "ok" | "error"; text: string } | null>(null);

  const refresh = useCallback(() => {
    if (account) myApps().then((r) => setMine(r.apps)).catch(() => undefined);
  }, [account]);
  useEffect(refresh, [refresh]);

  const sideload = async (file: File | undefined) => {
    if (!file) return;
    setMessage(null);
    try {
      onSideload(await prepareSideload(await readFileText(file)));
    } catch (err) {
      setMessage({ kind: "error", text: friendlyError(err) });
    }
  };

  const publish = async (file: File | undefined) => {
    if (!file) return;
    setMessage(null);
    try {
      const pkg = JSON.parse(await readFileText(file)) as unknown;
      const r = await publishApp(pkg);
      setMessage({ kind: "ok", text: `Published ${r.id} ${r.version}. It's live in the Store.` });
      refresh();
    } catch (err) {
      setMessage({ kind: "error", text: err instanceof SyntaxError ? "That file isn't an Aevora app package (.aevora)." : friendlyError(err) });
    }
  };

  return (
    <div className="dev-tab">
      <section className="account-card">
        <b>Build an app</b>
        <span className="ae-dim">An Aevora app is a manifest and an HTML file. The <code>aevora</code> object gives it storage, files, notifications and AI, each behind a permission.</span>
        <pre className="dev-code">{`npx aevora-app new my-app      # starter app
npx aevora-app pack my-app     # → my-app.aevora`}</pre>
        <span className="ae-dim">Run these from the Aevora repo (packages/sdk). See docs/APPS.md for the full SDK.</span>
      </section>

      <div className="account-cards">
        <label className="account-card file-card">
          <b>Try it on this device</b>
          <span className="ae-dim">Install a .aevora file without publishing. Only you get it.</span>
          <span className="ae-btn">Choose .aevora file…</span>
          <input id="sideload-file" type="file" accept=".aevora,application/json" hidden onChange={(e) => { void sideload(e.target.files?.[0]); e.target.value = ""; }} />
        </label>
        <label className={`account-card file-card ${account ? "" : "is-disabled"}`}>
          <b>Publish to the Store</b>
          <span className="ae-dim">{account ? "Everyone using this Aevora Cloud can install it. Bump the version to update." : "Sign in to Aevora ID to publish."}</span>
          <span className="ae-btn primary">Publish .aevora file…</span>
          <input id="publish-file" type="file" accept=".aevora,application/json" hidden disabled={!account} onChange={(e) => { void publish(e.target.files?.[0]); e.target.value = ""; }} />
        </label>
      </div>
      {message && <p className={`notice ${message.kind === "error" ? "error" : ""}`} role="status">{message.text}</p>}

      {account && mine.length > 0 && (
        <>
          <div className="settings-subhead">Your published apps</div>
          <div className="installed-list">
            {mine.map((a) => (
              <div key={a.id} className="installed-row">
                <div className="detail-head">
                  <span className="store-icon">{a.icon}</span>
                  <div><b>{a.name}</b><div className="ae-dim">{a.id} · v{a.version} · {a.installs} installs</div></div>
                  <div className="ae-topbar-spacer" />
                  <button className="ae-btn danger" onClick={async () => { await unpublishApp(a.id).catch(() => undefined); refresh(); }}>Unpublish</button>
                </div>
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  );
}
