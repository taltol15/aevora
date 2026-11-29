# Aevora architecture

## Principles

1. **Intent over navigation.** The main way to use Aevora is to say what you want. Apps are still here, but the intent bar comes first.
2. **The AI acts through a narrow, typed API.** Models never touch the UI or the DOM directly. They call *system tools* (`open_app`, `set_theme`, `create_surface`, …), and every call is validated in `packages/core/src/actions.ts` before it runs. An invalid call is rejected, and the error goes back to the model so it can correct itself.
3. **Generated UI is data, not code.** A *surface* is a list of blocks drawn from a fixed vocabulary (stats, checklist, chart, timer, button…). The shell renders them natively, so a surface always matches the system theme and can never run scripts.
4. **Personalization is data too.** A theme is a validated object (colors must be hex, numbers are clamped). The AI, the Settings app and future Store themes all go through the same sanitizer, so nothing can inject CSS.
5. **Provider-neutral AI.** Apps ask the *Aevora AI service*, never a vendor. The service routes to the configured provider and falls back to the on-device engine when that provider fails.
6. **Offline first.** Aevora is useful with no network and no key. Cloud features add to that; they are never required.

## Layers

```
┌──────────────────────────────────────────────────────────────┐
│ Aevora OS shell (apps/shell)                                 │
│  windows · dock · intent bar · apps · surface renderer       │
├──────────────────────────────────────────────────────────────┤
│ Aevora AI service (packages/ai)                              │
│  runIntent() → on-device | Anthropic | OpenAI | Ollama       │
│  (planned: Aevora AI managed service via Aevora Cloud)       │
├──────────────────────────────────────────────────────────────┤
│ Aevora Core (packages/core)                                  │
│  system actions + validation · themes · surfaces · VFS       │
├──────────────────────────────────────────────────────────────┤
│ Host                                                         │
│  today: any browser (PWA) · next: native wrappers ·          │
│  later: Aevora Kernel (Rust microkernel) on owned hardware   │
└──────────────────────────────────────────────────────────────┘
```

### How a request flows

1. The user types into the intent bar, the terminal (`? …`), or clicks a surface button.
2. `submitIntent()` builds a **system context**: open windows, theme, spaces, recent notes, device type, time.
3. `runIntent()` loads the provider adapter on demand (provider SDKs are not in the boot bundle) and runs a tool loop.
4. Each tool call goes through `parseToolCall()`. Valid calls become a `SystemAction`, which the shell runs through `executeAction()`. The result is sent back to the model.
5. The model's final sentence is shown in the intent bar and kept in short conversation memory.

## Roadmap

| Milestone | Scope |
|---|---|
| **M1: Genesis** ✅ | Core, shell, intent bar, generative surfaces, natural-language theming, spaces, BYOK AI, offline engine, PWA |
| **M2: Continuity** ✅ | Aevora ID (passkeys, device linking, sessions, encrypted key vault), Aevora Cloud (Hono + PostgreSQL, AI relay, Docker), Aevora Sync (Yjs CRDTs; files, theme, spaces and AI preferences sync live and offline-first) |
| **M3: Ecosystem** ✅ | App SDK (manifest, permissions, `aevora` API, CLI), sandboxed app runtime, Aevora Store (publish, browse, signed packages), installed apps + app data sync |
| **M4: Aevora AI** ✅ | Managed AI on Aevora Cloud (no key for users), tiered model routing, metered per-person and server budgets, invite-only sign-up with an owner role. Still to come: on-device small models and natural-language automations |
| **M5: Aevora Kernel** 🚧 | Done: Rust kernel booting on BIOS and UEFI via Limine; GDT/IDT on stable Rust; frame allocator and heap; capabilities with rights and transfer; channels; async tasks; graphical console and shell; self-tests in CI. Next: user mode, preemption, virtio drivers as services, then the Core API so the shell and apps run on it. See [KERNEL.md](KERNEL.md) |

## Aevora ID, Cloud and Sync (M2)

```
 device A ──┐                         ┌── PostgreSQL
 device B ──┼── /api  (HTTPS + WSS) ──┤   users · credentials · sessions
 device C ──┘   Aevora Cloud (Hono)   └── docs (Yjs state) · vault (AES-GCM)
                 ├─ /api/id     passkeys, link codes, devices
                 ├─ /api/vault  encrypted provider keys (write-only from browsers)
                 ├─ /api/ai     relay: session → vaulted key → provider
                 ├─ /api/files  the same files over HTTP, and live over a WebSocket
                 │              (/api/files/live), for the Aevora Kernel
                 └─ /api/sync   WebSocket, one live Y.Doc per user
```

- **One origin.** The cloud serves the OS at `/` and the API at `/api` (in development, Vite forwards `/api`). That removes CORS setup, and passkeys bind to the address people actually open.
- **Identity.** Passkeys (WebAuthn, discoverable credentials) handle sign-up and sign-in. Device linking uses a one-time 8-character code that expires after 5 minutes, can be claimed once, and is rate-limited per IP. Sessions are random 256-bit tokens; only their SHA-256 is stored. A device signed out elsewhere is disconnected from sync within a minute.
- **Sync model.** Each user has one Yjs document: `files` (Y.Map of Y.Text, so concurrent edits merge per character), `settings` (theme, AI preferences) and `spaces`. Open windows are per device on purpose. Each device keeps the document in IndexedDB, so offline edits persist and merge on reconnect. On a device's first sign-in, the account's state is adopted, and local notes the account doesn't have are added to it.
- **Vault and relay.** Keys are encrypted with AES-256-GCM, with associated data `user:provider`, so one row's ciphertext can't be moved to another. Browsers can write keys and see a 4-character hint, but can never read them back. AI requests carry the Aevora session token; the relay replaces it with the real key and forwards only an allowlist of headers.

## Apps and the Store (M3)

```
 ┌──────────── Aevora OS (trusted) ─────────────┐
 │ AppHost: createHostHandler(manifest, granted)│◄── MessagePort ──┐
 │   storage · files · notify · ai · window     │                  │
 └──────────────────────────────────────────────┘   ┌──────────────┴──────────────┐
                                                    │ iframe sandbox=allow-scripts │
                                                    │ opaque origin + strict CSP   │
                                                    │ app HTML + window.aevora     │
                                                    └──────────────────────────────┘
```

- **Package:** `{format, manifest, html}`. The digest is SHA-256 over canonical JSON. The Store signs the digest with Ed25519. The OS pins the Store key the first time it sees it, verifies the signature on install and before each launch, and also checks the recorded digest.
- **Permissions** are checked twice: the method must need a permission the manifest declares, and the user must have it granted. Granting a permission the manifest doesn't declare has no effect.
- **Transport:** right after the app's document loads, the OS hands the app's `srcdoc` one `MessagePort`, gated by a random nonce. Window `postMessage` is never trusted. If the frame loads a second time (the app navigated away), the OS stops the app.
- **Limits:** 64 KB per storage value, 1 MB per app, 1 MB per file write, 20 AI calls and 10 notifications per minute.
- **Sync:** installed apps live in the user's document (`apps`), and app data per key (`appdata`). An app installed on the laptop appears on the phone, and two devices changing different keys both keep their change.
- **Known limit:** CSP can't block navigation, so an app could still put data into a URL it navigates to, at the moment it is stopped. Apps without the `files.read` permission have little to leak this way.

## Aevora AI (M4)

- **Endpoint:** `/api/ai/aevora/v1/messages`, the same shape as Anthropic's Messages API, so the existing adapter works unchanged. The Aevora session token takes the place of an API key.
- **Tiers:** the client asks for `aevora-fast` (apps) or `aevora-smart` (intent bar), and the server maps each to a real model. The smart tier gets Anthropic's server-side refusal fallback.
- **Request filter:** only plain Messages fields pass; output is capped at 16K tokens; streaming and server-side tools (which cost extra) are refused.
- **Metering:** every response's `usage` is priced per model (including cache reads and writes) and added to `ai_usage(user, day)`. Budgets are checked before each request: one allowance per person per day, and one cap for the server per month.
- **Who can spend:** in production, sign-up is invite-only. The first account is the owner, who creates single-use invite codes valid for 7 days.

## Security notes

- Without the vault, BYOK keys live in browser storage on the user's device, and the Anthropic SDK runs with `dangerouslyAllowBrowser`. That is acceptable only because the key belongs to the person using it. The vault removes this.
- The Aevora session token is in browser storage too. Moving it to an HttpOnly cookie is planned, which needs CSRF protection for the API.
- Passkeys require a secure context: use HTTPS anywhere except localhost.
- The service worker caches only the app shell and hashed assets. It never touches `/api/*`, and the API sends `Cache-Control: no-store`, so personal data isn't kept in caches.
- All model output that changes state passes through the validators in `packages/core`. They are covered by tests in `packages/core/src/core.test.ts` and `packages/ai/src/ai.test.ts`.
