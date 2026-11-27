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
| **M2: Continuity** | Aevora ID (passkeys/OIDC, key vault), Aevora Cloud (API + Postgres + object storage), Aevora Sync (Yjs CRDTs: VFS, spaces and settings sync live across devices) |
| **M3: Ecosystem** | App SDK (sandboxed iframes / WASM + capability permissions), Aevora Store (apps, surfaces, themes), signed packages |
| **M4: Aevora AI** | Managed AI service (no key needed), model routing, usage tiers, on-device small models, natural-language automations ("when I connect to work Wi-Fi, open my Work space") |
| **M5: Aevora Kernel** | Capability-based Rust microkernel: QEMU first, then x86-64 PCs and Raspberry Pi. It hosts the same Core API, so the shell and apps run unchanged |

## Security notes (M1)

- BYOK keys live in browser storage on the user's device. The Anthropic SDK is used with `dangerouslyAllowBrowser`, which is acceptable only because the key belongs to the person using it. The managed Aevora AI service (M4) will keep provider keys server-side.
- All model output that changes state passes through the validators in `packages/core`. They are covered by tests in `packages/core/src/core.test.ts` and `packages/ai/src/ai.test.ts`.
