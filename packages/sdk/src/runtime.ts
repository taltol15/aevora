/**
 * The in-app SDK. The OS injects this script into every app as `window.aevora`.
 * It is plain ES2019 so it runs in any browser without a build step.
 *
 * Transport: the OS hands the app a private MessagePort once, right after the
 * app's document loads. All calls go over that port, never over window
 * postMessage, so a page the app navigates to can't impersonate it.
 */
export function sdkRuntime(nonce: string): string {
  return `(function () {
  "use strict";
  var NONCE = ${JSON.stringify(nonce)};
  var port = null, nextId = 1, pending = {}, queue = [], listeners = {};
  var readyResolve, readyPromise = new Promise(function (r) { readyResolve = r; });

  function send(msg) { if (port) port.postMessage(msg); else queue.push(msg); }
  function call(method, params) {
    return new Promise(function (resolve, reject) {
      var id = nextId++;
      pending[id] = { resolve: resolve, reject: reject };
      send({ id: id, method: method, params: params || {} });
    });
  }
  function emit(event, data) {
    (listeners[event] || []).forEach(function (cb) { try { cb(data); } catch (e) { console.error(e); } });
  }
  function applyTheme(t) {
    if (!t || !t.vars) return;
    var root = document.documentElement;
    Object.keys(t.vars).forEach(function (k) { root.style.setProperty(k, t.vars[k]); });
    root.style.colorScheme = t.mode;
    root.dataset.mode = t.mode;
  }

  window.addEventListener("message", function onConnect(ev) {
    var d = ev.data;
    if (!d || d.aevora !== "connect" || d.nonce !== NONCE || !ev.ports || !ev.ports[0] || port) return;
    window.removeEventListener("message", onConnect);
    port = ev.ports[0];
    port.onmessage = function (e) {
      var m = e.data || {};
      if (m.event) {
        if (m.event === "theme") applyTheme(m.data);
        emit(m.event, m.data);
        return;
      }
      var p = pending[m.id];
      if (!p) return;
      delete pending[m.id];
      if (m.error) { var err = new Error(m.error.message); err.code = m.error.code; p.reject(err); }
      else p.resolve(m.result);
    };
    var q = queue; queue = [];
    q.forEach(send);
    call("app.info").then(function (info) { applyTheme(info.theme); readyResolve(info); });
  });

  // The system shortcut (Ctrl/Cmd+K: the intent bar) must work while an app has focus.
  window.addEventListener("keydown", function (e) {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key === "k" || e.key === "K")) {
      e.preventDefault();
      send({ shortcut: "intent" });
    }
  }, true);

  var aevora = {
    version: "1",
    ready: readyPromise,
    on: function (event, cb) { (listeners[event] = listeners[event] || []).push(cb); return function () {
      listeners[event] = (listeners[event] || []).filter(function (x) { return x !== cb; }); }; },
    storage: {
      get: function (key) { return call("storage.get", { key: key }); },
      set: function (key, value) { return call("storage.set", { key: key, value: value }); },
      remove: function (key) { return call("storage.remove", { key: key }); },
      keys: function () { return call("storage.keys"); }
    },
    files: {
      list: function (dir) { return call("files.list", { dir: dir || "/" }); },
      read: function (path) { return call("files.read", { path: path }); },
      write: function (path, content) { return call("files.write", { path: path, content: content }); },
      remove: function (path) { return call("files.remove", { path: path }); }
    },
    notify: function (message) { return call("notify", { message: message }); },
    ai: { complete: function (prompt, options) { return call("ai.complete", { prompt: prompt, system: options && options.system }); } },
    window: { setTitle: function (title) { return call("window.setTitle", { title: title }); } }
  };
  Object.freeze(aevora.storage); Object.freeze(aevora.files); Object.freeze(aevora.ai); Object.freeze(aevora.window);
  Object.defineProperty(window, "aevora", { value: Object.freeze(aevora), writable: false, configurable: false });
})();`;
}

/** Native-looking defaults so apps match the OS without extra work. */
export const BASE_CSS = `
*,*::before,*::after{box-sizing:border-box}
html{height:100%}
body{margin:0;min-height:100%;font-family:var(--ae-font,system-ui,sans-serif);color:var(--ae-text,#eee);background:transparent;font-size:14px;line-height:1.5;-webkit-font-smoothing:antialiased}
button,input,select,textarea{font:inherit;color:inherit}
.btn{border:1px solid var(--ae-border);background:var(--ae-surface-soft);padding:7px 14px;border-radius:calc(var(--ae-radius,12px)*.6);cursor:pointer}
.btn:hover{border-color:rgba(var(--ae-accent-rgb),.55)}
.btn.primary{background:var(--ae-accent);color:var(--ae-on-accent);border-color:transparent;font-weight:600}
.btn:disabled{opacity:.45;cursor:default}
input,textarea,select{width:100%;padding:8px 10px;border-radius:calc(var(--ae-radius,12px)*.5);border:1px solid var(--ae-border);background:var(--ae-surface-soft);outline:none}
input:focus,textarea:focus,select:focus{border-color:var(--ae-accent)}
.card{padding:14px;border-radius:calc(var(--ae-radius,12px)*.7);border:1px solid var(--ae-border);background:var(--ae-surface-soft)}
.dim{color:var(--ae-text-dim)}
.accent{color:var(--ae-accent)}
`;
