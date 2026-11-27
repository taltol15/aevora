# ◆ Aevora

**An operating system that forms around you.** Cloud-native, AI-native, and built to run on any device, from a desktop to a phone.

Aevora has no start menu. You press <kbd>⌘/Ctrl K</kbd> (or tap **Ask Aevora**) and say what you want. The OS opens things, restyles itself, arranges your windows, or builds a live UI *surface* for you on the spot. It works in English, Hebrew, or any other language your AI provider speaks.

> Status: **0.1 "Genesis"**, Milestone 1 (Core + OS shell). It runs in any modern browser and installs as a PWA.

| Desktop | AI-generated surface | Phone |
|---|---|---|
| ![Desktop](docs/screenshots/desktop.png) | ![Surface](docs/screenshots/ai-surface.png) | ![Phone](docs/screenshots/mobile.png) |

## Quick start

```bash
pnpm install
pnpm dev          # http://localhost:5173
```

Other scripts: `pnpm test`, `pnpm typecheck`, `pnpm build`.

Out of the box, Aevora uses its **on-device intent engine**, so it works offline with no key. To turn on the full AI, open **Settings → AI** and choose a provider:

| Provider | What you need |
|---|---|
| On-device | Nothing. Understands common commands in English and Hebrew |
| Anthropic Claude | An Anthropic API key (default model `claude-opus-5-5`) |
| OpenAI | An OpenAI API key, or any OpenAI-compatible endpoint |
| Ollama | A local Ollama server (set `OLLAMA_ORIGINS` so the page can reach it) |
| Aevora AI | *Planned:* managed, no key. Arrives with Aevora Cloud + ID |

Keys are stored only in your browser and sent only to the provider you picked.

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
| **Aevora ID** | One identity, passkeys, key vault | Planned (M2) |
| **Aevora Cloud** | Backend: API, storage, database | Planned (M2) |
| **Aevora Sync** | Offline-first, CRDT-based continuity across devices | Planned (M2) |
| **Aevora Store** | Apps, surfaces and themes; SDK for developers | Planned (M3) |
| **Aevora Workspace** | Files, docs and a terminal in the cloud | Partly here (Files, Notes, Terminal) |
| **Aevora Kernel** | A capability-based Rust microkernel for devices Aevora fully owns | Planned (M5) |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the pieces fit together and the roadmap.

## Repository layout

```
apps/shell        Aevora OS shell (React + Vite, PWA)
packages/core     Framework-free core: themes, surfaces, actions, VFS, offline intents
packages/ai       AI service: provider adapters (Anthropic, OpenAI, Ollama) + routing
docs/             Architecture and roadmap
```
