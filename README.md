# ◆ Aevora

**An operating system that forms around you.** Website, guide and help: [aevora-site-production.up.railway.app](https://aevora-site-production.up.railway.app). Cloud-native, AI-native, and built to run on any device, from a desktop to a phone.

Aevora has no start menu. You press <kbd>⌘/Ctrl K</kbd> (or tap **Ask Aevora**) and say what you want. The OS opens things, restyles itself, arranges your windows, or builds a live UI *surface* for you on the spot. It works in English, Hebrew, or any other language your AI provider speaks.

> Status: **1.2 "Metal"**. Milestones 1–4 are done: Core + OS shell; Aevora ID, Cloud and Sync; Aevora Store + app SDK; Aevora AI. Milestone 5 is under way: the Aevora Kernel, written in Rust, boots on BIOS and UEFI, runs programs in user mode with preemptive scheduling, keeps files on its own file system, talks to the network (DHCP, DNS, TCP, TLS), has resizable windows with real fonts and a text editor, folders, Aevora AI built in (Ctrl+K), and syncs files live with your Aevora ID. Its ISO boots on VMware ESXi ([how](https://aevora-site-production.up.railway.app/kb/esxi/)). Aevora runs in any modern browser and installs as a PWA.

| AI-generated surface | Aevora ID: link a device | Synced note on a phone |
|---|---|---|
| ![Surface](docs/screenshots/ai-surface.png) | ![Account](docs/screenshots/account.png) | ![Phone](docs/screenshots/mobile.png) |
| **Aevora Store** | **Permissions before install** | **All apps on a phone** |
| ![Store](docs/screenshots/store.png) | ![Permissions](docs/screenshots/app-permissions.png) | ![Apps](docs/screenshots/phone-apps.png) |

## Quick start

```bash
pnpm install
pnpm dev          # OS on http://localhost:5173 + Aevora Cloud on :8787
```

`pnpm dev` starts both parts. The cloud uses an embedded Postgres (stored in `apps/cloud/data`), so you don't have to install anything else. Other scripts: `pnpm test`, `pnpm typecheck`, `pnpm build`.

### Put Aevora online (Railway)

The fastest way to run Aevora on HTTPS, for all your devices, is to deploy it to Railway. It takes about 10 minutes, step by step: **[docs/DEPLOY.md](docs/DEPLOY.md)**.

### Run your own Aevora Cloud (Docker)

```bash
export AEVORA_VAULT_KEY=$(openssl rand -base64 32)   # keep this safe and never change it
docker compose up --build                             # then open http://localhost:8787
```

This runs PostgreSQL and the Aevora server, which serves both the OS and the API from one address. To use it from other devices, put it behind HTTPS (passkeys require it) and set `AEVORA_ORIGINS` to the public address, e.g. `https://aevora.example.com`.

| Variable | Meaning |
|---|---|
| `DATABASE_URL` | PostgreSQL connection string. If it isn't set, the embedded Postgres in `AEVORA_DATA_DIR` is used |
| `AEVORA_ORIGINS` | Comma-separated addresses people open Aevora at. Passkeys and the API only accept these |
| `AEVORA_VAULT_KEY` | 32+ random characters (or base64 of 32 bytes). Encrypts stored AI keys and the Store key. Required in production; never change it |
| `AEVORA_SHELL_DIR` | Built OS to serve at `/` (the Docker image sets this) |
| `AEVORA_TRUST_PROXY` | Set to `1` behind a reverse proxy, so rate limits see real client addresses |
| `AEVORA_STORE_KEY` | Ed25519 private key (PKCS#8, base64) that signs Store packages. If it isn't set, one is created and stored encrypted in the database. Devices pin it |
| `AEVORA_SEED_DIR` | Folder of apps to publish on startup (default: `examples/apps`; `none` to skip) |

### Aevora ID and Sync

Open **Settings → Account**:

- **Create Aevora ID** with a passkey (fingerprint, face or device PIN). There are no passwords.
- **Link a device**: a signed-in device shows a one-time code, and the new device enters it. This also works where passkeys can't, such as a phone opening `http://192.168.x.x:5173` on your home network.
- Files, notes, theme, spaces and AI preferences then sync live across devices. Edits made offline merge when the device reconnects, including two devices editing the same note.
- **Key vault**: under Settings → AI you can move your provider key into the vault. It is encrypted on your server and never sent back to a browser. All your devices can use it, because AI requests go through your cloud.

### Aevora AI

The owner of an Aevora Cloud adds one AI key to the server, and everyone signed in gets AI without a key of their own:

- **Routing:** quick tasks (apps, translation) use a fast model, and the intent bar uses a stronger one. The server chooses the models, so they can change without updating anyone's device.
- **Budgets:** a daily allowance per person and a monthly cap for the whole server, metered from real token usage. Everyone sees their own use, and the owner sees everyone's, under Settings → AI.
- **Invite-only:** in production, only people with an invite from the owner can create an account (Settings → Account → Invite someone). The first account on a server is its owner.

| Variable | Default | Meaning |
|---|---|---|
| `ANTHROPIC_API_KEY` | (none) | Turns Aevora AI on |
| `AEVORA_AI_DAILY_USD` | `0.5` | Daily allowance per person, in dollars |
| `AEVORA_AI_OWNER_DAILY_USD` | `5` | Daily allowance for the owner |
| `AEVORA_AI_MONTHLY_USD` | `20` | Cap for the whole server per month |
| `AEVORA_AI_FAST_MODEL` / `AEVORA_AI_SMART_MODEL` | `claude-haiku-5-5` / `claude-opus-5-5` | Models behind each tier |
| `AEVORA_REGISTRATION` | `invite` in production | `open` lets anyone sign up |

### Aevora Store and apps

Open **Store** in the dock to install apps. Each app shows what it can do before you install it, and you can turn permissions off later. Installed apps and their data sync to your other devices. On a phone, all your apps are under **⊞** in the dock.

To build your own app, see **[docs/APPS.md](docs/APPS.md)**:

```bash
node packages/sdk/bin/aevora-app.mjs new my-app
node packages/sdk/bin/aevora-app.mjs pack my-app   # then Store → Developer → Publish
```

### Aevora Kernel

```bash
cd kernel && scripts/run.sh            # boots the kernel in QEMU
scripts/run.sh selftest                 # runs its self-tests (BIOS); AEVORA_UEFI=1 for UEFI
# in the kernel shell: run hello · run snoop · ps · ls · ping 10.0.2.2 · fetch http://10.0.2.100/
# with the mouse: click Clock or Sketch in the top bar
```

![Aevora Kernel](docs/screenshots/kernel.png)

Details, design and roadmap: **[docs/KERNEL.md](docs/KERNEL.md)**.

## Things to try

- “make it feel like a calm forest at night”
- “plan my week as a checklist”
- “תכין לי לוח בקרה של הרגלים יומיים”
- “timer 25 minutes”
- “open notes and terminal, then tile the windows”
- “save this as my Work space”, then later “switch to Work”
- “I need a habit tracker” (opens the Store; you choose whether to install)
- “open calculator” (works for installed apps too)

## The ecosystem

| Component | Role | Status |
|---|---|---|
| **Aevora Core** | Theme engine, generative-UI surfaces, system actions, virtual file system | ✅ `packages/core` |
| **Aevora OS** | The shell: windows, dock, intent bar, apps. Adapts to desktop and phone | ✅ `apps/shell` |
| **Aevora AI** | Provider-neutral intent layer with an on-device fallback | ✅ `packages/ai` (BYOK); managed service planned |
| **Aevora ID** | Passkeys, device linking, sessions, encrypted key vault | ✅ `apps/cloud` |
| **Aevora Cloud** | Your own server: API, PostgreSQL, AI relay; serves the OS | ✅ `apps/cloud`, Docker |
| **Aevora Sync** | Offline-first sync built on Yjs CRDTs | ✅ `packages/sync` + `apps/shell/src/cloud` |
| **Aevora Store** | Sandboxed apps with permissions, signed packages, publishing, SDK + CLI | ✅ `packages/sdk`, `apps/cloud`, Store app |
| **Aevora Workspace** | Files, docs and a terminal in the cloud | Partly here (Files, Notes, Terminal) |
| **Aevora Kernel** | Capability-based Rust kernel: boots on BIOS/UEFI, user-mode processes with preemption, syscalls gated by capabilities, PCI + virtio drivers as services, AevFS, TCP/IP + TLS, a compositor with windows and real fonts, Aevora ID link + live file sync, folders, Aevora AI with kernel tools, a text editor, self-tests in CI | 🚧 `kernel/` ([docs/KERNEL.md](docs/KERNEL.md)) |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the pieces fit together and the roadmap.

## Repository layout

```
apps/shell        Aevora OS shell (React + Vite, PWA)
apps/cloud        Aevora Cloud: ID, vault, AI relay, sync hub (Hono + PostgreSQL/PGlite)
packages/core     Framework-free core: themes, surfaces, actions, VFS, offline intents
packages/ai       AI service: provider adapters (Anthropic, OpenAI, Ollama) + routing
packages/sync     Sync document schema and wire protocol, shared by client and server
packages/sdk      App SDK: manifest, permissions, sandbox host, signing, `aevora-app` CLI
kernel            Aevora Kernel (Rust, no_std): boot, interrupts, memory, capabilities, processes, drivers, shell
kernel/user       User programs for the kernel and their runtime (aevora-rt)
site              The website: product pages, guide, help center; built from site/content + docs/
examples/apps     Example apps (they also fill the Store on first start)
docs/             Architecture and roadmap
```
