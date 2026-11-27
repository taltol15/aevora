# Building apps for Aevora

An Aevora app is a **manifest** plus **one HTML file**. It runs in a sandbox and reaches the system only through the `aevora` object, and only for the permissions it declares and the user approves.

## Quick start

```bash
cd packages/sdk
node bin/aevora-app.mjs new ~/my-app       # starter app: manifest.json, index.html, app.js, style.css
node bin/aevora-app.mjs pack ~/my-app      # → com.example.my-app-1.0.0.aevora
```

Then, in Aevora: **Store → Developer**.

- **Try it on this device** installs the `.aevora` file only for you (it's marked unsigned).
- **Publish to the Store** makes it installable for everyone on your Aevora Cloud. This requires signing in to Aevora ID.

`pack` inlines your local scripts, stylesheets and images into a single file. Scripts and styles from other sites aren't allowed; bundle them into the app instead.

## manifest.json

```json
{
  "id": "com.example.my-app",
  "name": "My App",
  "version": "1.0.0",
  "icon": "✨",
  "description": "What it does, in a sentence or two.",
  "category": "utilities",
  "author": "You",
  "permissions": ["storage", "notifications"],
  "window": { "width": 420, "height": 360 }
}
```

| Field | Rules |
|---|---|
| `id` | Reverse domain, lowercase, at least 3 parts. The first developer to publish an id owns it |
| `version` | `MAJOR.MINOR.PATCH`. Every Store update must be higher than the last |
| `category` | `productivity`, `utilities`, `creativity`, `learning`, `lifestyle`, `developer`, `fun` |
| `permissions` | Any of the list below. Leave it out if the app needs nothing |

## Permissions

| Permission | Unlocks | Shown to the user as |
|---|---|---|
| `storage` | `aevora.storage.*` | Save its own data (syncs across devices) |
| `notifications` | `aevora.notify()` | Show notifications |
| `files.read` | `aevora.files.list()`, `read()` | Read your files |
| `files.write` | `aevora.files.write()`, `remove()` | Create and change files |
| `ai` | `aevora.ai.complete()` | Use your AI |
| `network:<host>` | `fetch()` to `https://<host>` only | Connect to `<host>` |

Users approve permissions when they install, and can turn any of them off later in **Store → Installed**. When the user turns a permission off, the matching calls reject with `err.code === "permission_denied"`. Handle that case.

## The `aevora` API

All calls return promises. Wait for `aevora.ready` before your first call (calls made earlier are queued).

```js
const info = await aevora.ready;           // { app: {id, name, version}, permissions, theme, locale }

await aevora.storage.set("todos", [...]);  // any JSON value, ≤ 64 KB per key, 1 MB per app
await aevora.storage.get("todos");         // → value or null
await aevora.storage.keys();
await aevora.storage.remove("todos");
aevora.on("storage", reload);              // data changed (e.g. synced from another device)

await aevora.files.list("/Notes");         // → [{ name, path, type: "file" | "dir" }]
await aevora.files.read("/Notes/a.md");    // → string
await aevora.files.write("/Notes/b.md", "# Hi");

await aevora.notify("Done!");              // ≤ 10 per minute
const text = await aevora.ai.complete("Summarize: …", { system: "Reply in one sentence." }); // ≤ 20 per minute
await aevora.window.setTitle("Chapter 2");
aevora.on("theme", (theme) => { /* theme.mode, theme.vars */ });
```

`aevora.ai.complete` returns text only. Apps can never make the AI act on the system.

## Looking native

Apps get the system theme as CSS variables, and they update live when the user changes the look:

`--ae-accent`, `--ae-accent-rgb`, `--ae-on-accent`, `--ae-text`, `--ae-text-dim`, `--ae-surface-soft`, `--ae-surface-strong`, `--ae-border`, `--ae-radius`, `--ae-font`

Ready-made classes: `.btn`, `.btn.primary`, `.card`, `.dim`, `.accent`. Inputs, selects and textareas are styled automatically. Leave `body` transparent, and the app sits on the window's glass like the built-in apps.

## The sandbox

Every app runs in an iframe with `sandbox="allow-scripts allow-forms"` and an opaque origin, under this Content Security Policy:

```
default-src 'none'; script-src 'unsafe-inline' blob:; style-src 'unsafe-inline';
img-src data: blob: <network hosts>; connect-src <network hosts or 'none'>;
form-action 'none'; base-uri 'none'; frame-src 'none'
```

Inside the sandbox, an app:

- can't read the OS's page, storage, cookies or other apps;
- can't reach the network except the hosts it declared;
- can't use `eval` or `new Function`;
- talks to the OS only over a private `MessagePort`. The OS checks every call against the app's granted permissions;
- is stopped if it navigates away from its own document.

Store packages are signed by the Store (Ed25519). Aevora checks the signature when installing and again before each launch.

## Examples

`examples/apps/` holds the apps that ship in the Store, each using different permissions:

| App | Shows |
|---|---|
| Calculator | No permissions at all |
| Focus | `storage` + `notifications` |
| Habits | `storage` syncing live between devices |
| Translator | `ai` |
| Markdown Reader | `files.read` |
| Weather | `network:` for two specific hosts |
