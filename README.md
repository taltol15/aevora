# ◆ Aevora

**An operating system that forms around you.** Cloud-native, AI-native, and built to run on any device, from a desktop to a phone.

Aevora has no start menu. You press <kbd>⌘/Ctrl K</kbd> (or tap **Ask Aevora**) and say what you want. The OS opens things, restyles itself, arranges your windows, or builds a live UI *surface* for you on the spot. It works in English, Hebrew, or any other language your AI provider speaks.

> Status: **0.2 "Continuity"**. Milestone 1 (Core + OS shell) and Milestone 2 (Aevora ID, Cloud and Sync) are done. Aevora runs in any modern browser and installs as a PWA.

| AI-generated surface | Aevora ID: link a device | Synced note on a phone |
|---|---|---|
| ![Surface](docs/screenshots/ai-surface.png) | ![Account](docs/screenshots/account.png) | ![Phone](docs/screenshots/mobile.png) |

## Quick start

```bash
pnpm install
pnpm dev          # OS on http://localhost:5173 + Aevora Cloud on :8787
```

`pnpm dev` starts both parts. The cloud uses an embedded Postgres (stored in `apps/cloud/data`), so you don't have to install anything else. Other scripts: `pnpm test`, `pnpm typecheck`, `pnpm build`.

### Run your own Aevora Cloud (Docker)

```bash
export AEVORA_VAULT_KEY=$(openssl rand -base64 32)   # keep this safe: it encrypts the key vault
docker compose up --build                             # then open http://localhost:8787
```

This runs PostgreSQL and the Aevora server, which serves both the OS and the API from one address. To use it from other devices, put it behind HTTPS (passkeys require it) and set `AEVORA_ORIGINS` to the public address, e.g. `https://aevora.example.com`.

| Variable | Meaning |
|---|---|
| `DATABASE_URL` | PostgreSQL connection string. If it isn't set, the embedded Postgres in `AEVORA_DATA_DIR` is used |
| `AEVORA_ORIGINS` | Comma-separated addresses people open Aevora at. Passkeys and the API only accept these |
| `AEVORA_VAULT_KEY` | 32 random bytes, base64. Encrypts stored AI keys. Required in production |
| `AEVORA_SHELL_DIR` | Built OS to serve at `/` (the Docker image sets this) |
| `AEVORA_TRUST_PROXY` | Set to `1` behind a reverse proxy, so rate limits see real client addresses |

### Aevora ID and Sync

Open **Settings → Account**:

- **Create Aevora ID** with a passkey (fingerprint, face or device PIN). There are no passwords.
- **Link a device**: a signed-in device shows a one-time code, and the new device enters it. This also works where passkeys can't, such as a phone opening `http://192.168.x.x:5173` on your home network.
- Files, notes, theme, spaces and AI preferences then sync live across devices. Edits made offline merge when the device reconnects, including two devices editing the same note.
- **Key vault**: under Settings → AI you can move your provider key into the vault. It is encrypted on your server and never sent back to a browser. All your devices can use it, because AI requests go through your cloud.

## Things to try

- “make it feel like a calm forest at night”
- “plan my week as a checklist”
- “תכין לי לוח בקרה של הרגלים יומיים”
- “timer 25 minutes”
- “open notes and terminal, then tile the windows”
- “save this as my Work space”, then later “switch to Work”

## The ecosystem

| Component | Role | Status |
|---|---|---|
| **Aevora Core** | Theme engine, generative-UI surfaces, system actions, virtual file system | ✅ `packages/core` |
| **Aevora OS** | The shell: windows, dock, intent bar, apps. Adapts to desktop and phone | ✅ `apps/shell` |
| **Aevora AI** | Provider-neutral intent layer with an on-device fallback | ✅ `packages/ai` (BYOK); managed service planned |
| **Aevora ID** | Passkeys, device linking, sessions, encrypted key vault | ✅ `apps/cloud` |
| **Aevora Cloud** | Your own server: API, PostgreSQL, AI relay; serves the OS | ✅ `apps/cloud`, Docker |
| **Aevora Sync** | Offline-first sync built on Yjs CRDTs | ✅ `packages/sync` + `apps/shell/src/cloud` |
| **Aevora Store** | Apps, surfaces and themes; SDK for developers | Planned (M3) |
| **Aevora Workspace** | Files, docs and a terminal in the cloud | Partly here (Files, Notes, Terminal) |
| **Aevora Kernel** | A capability-based Rust microkernel for devices Aevora fully owns | Planned (M5) |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the pieces fit together and the roadmap.

## Repository layout

```
apps/shell        Aevora OS shell (React + Vite, PWA)
apps/cloud        Aevora Cloud: ID, vault, AI relay, sync hub (Hono + PostgreSQL/PGlite)
packages/core     Framework-free core: themes, surfaces, actions, VFS, offline intents
packages/ai       AI service: provider adapters (Anthropic, OpenAI, Ollama) + routing
packages/sync     Sync document schema and wire protocol, shared by client and server
docs/             Architecture and roadmap
```
