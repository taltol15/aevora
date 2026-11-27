import { useEffect, useLayoutEffect, useState } from "react";
import { themeToCssVars } from "@aevora/core";
import { useOS, type WindowState } from "./store";
import { isMobileViewport } from "./system";
import { syncWithAccount } from "./cloud/sync";
import { Window } from "./components/Window";
import { Surface } from "./components/Surface";
import { IntentBar } from "./components/IntentBar";
import { Dock, Toasts, TopBar } from "./components/Chrome";
import { WelcomeApp } from "./apps/Welcome";
import { NotesApp } from "./apps/Notes";
import { FilesApp } from "./apps/Files";
import { TerminalApp } from "./apps/Terminal";
import { SettingsApp } from "./apps/Settings";
import { StoreApp } from "./apps/Store";
import { AppHost } from "./components/AppHost";

function useMobile() {
  const [mobile, setMobile] = useState(isMobileViewport);
  useEffect(() => {
    const onResize = () => setMobile(isMobileViewport());
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return mobile;
}

function AppContent({ win }: { win: WindowState }) {
  switch (win.app) {
    case "welcome": return <WelcomeApp />;
    case "notes": return <NotesApp windowId={win.id} initialPath={win.arg} />;
    case "files": return <FilesApp />;
    case "terminal": return <TerminalApp />;
    case "settings": return <SettingsApp />;
    case "store": return <StoreApp query={win.arg} />;
    case "surface": return win.surface ? <Surface spec={win.surface} /> : null;
    case "app": return <InstalledAppWindow win={win} />;
  }
}

function InstalledAppWindow({ win }: { win: WindowState }) {
  const app = useOS((s) => (win.arg ? s.installed[win.arg] : undefined));
  if (!app) return <div className="app-problem ae-dim">This app is no longer installed.</div>;
  return <AppHost key={app.digest + app.granted.join(",")} app={app} windowId={win.id} />;
}

export function App() {
  const theme = useOS((s) => s.theme);
  const windows = useOS((s) => s.windows);
  const focusedId = useOS((s) => s.focusedId);
  const booted = useOS((s) => s.booted);
  const mobile = useMobile();

  useLayoutEffect(() => {
    const root = document.documentElement;
    for (const [k, v] of Object.entries(themeToCssVars(theme))) root.style.setProperty(k, v);
    root.dataset.mode = theme.mode;
    // Installed apps declare the same scheme, so their frames stay transparent (glass).
    root.style.colorScheme = theme.mode;
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", theme.wallpaper[0] ?? "#000");
  }, [theme]);

  // Aevora Sync follows the signed-in account.
  const accountId = useOS((s) => s.account?.user.id);
  useEffect(() => {
    syncWithAccount();
  }, [accountId]);

  // First boot: greet with the Welcome app.
  useEffect(() => {
    if (!booted) {
      useOS.getState().openWindow("welcome");
      useOS.getState().setBooted();
    }
  }, [booted]);

  const visible = windows.filter((w) => !w.minimized);
  // On phones only the top window is shown, full screen.
  const top = visible.find((w) => w.id === focusedId) ?? [...visible].sort((a, b) => b.z - a.z)[0];
  const mobileShown = mobile ? (top ? [top] : []) : visible;

  return (
    <div className={`ae-root ${mobile ? "is-mobile" : ""}`}>
      <div className="ae-wallpaper" aria-hidden />
      <TopBar />
      <main className="ae-desktop">
        {mobileShown.map((w) => (
          <Window key={w.id} win={w} mobile={mobile}>
            <AppContent win={w} />
          </Window>
        ))}
        {visible.length === 0 && (
          <div className="ae-empty">
            <div className="ae-empty-mark">◆</div>
            <p>Press <kbd className="ae-kbd">⌘/Ctrl K</kbd> or tap <b>Ask Aevora</b> and say what you want.</p>
          </div>
        )}
      </main>
      <Dock mobile={mobile} />
      <IntentBar />
      <Toasts />
    </div>
  );
}
