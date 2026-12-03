# Architecture and project structure

_The contributor's map. Start here before your first pull request._

## Architecture

Ereboard is a Tauri 2 app: the core is Rust (a Cargo workspace in `rust/`: `rust/core` without Tauri,
`rust/app` for the Tauri layer), the UI is React (`src/renderer`)
served to the system webviews. One window per host, one **floor** per repo. A host is a native
window holding a tab bar webview and one webview per floor (`rust/app/src/main_process/windows.rs`);
each floor is a React renderer bound to one repo and to that repo's hive. Two data planes feed
each floor:

```
┌──────────────────────────────────────────────────────────────────┐
│ Host window (Tauri window) — tab bar (src/renderer/tabs)          │
│ ┌──────────────────────────────────────────────────────────────┐ │
│ │ Floor (webview, React)                                       │ │
│ │  agent column │ agent panel: terminal (xterm.js) + Command   │ │
│ │  (AgentStrip) │ Center tabs, IDE / git panes, settings       │ │
│ └───────▲──────────────────────────────▲───────────────────────┘ │
└─────────┼ hook events / hive state     ┼ pty bytes / fs / git ────┘
          │ IPC (Tauri invoke/events: window.cth)
   ┌──────┴──────────┐            ┌──────┴─────────────┐
   │  Event plane    │            │  Terminal plane    │
   │  hooks / hive   │            │  portable-pty PTYs │
   │  router + god   │            │  + fs + git        │
   └──────▲──────────┘            └──────▲─────────────┘
          │ hook payloads                │ stdin / stdout
          └──────────┬───────────────────┘
              ┌──────┴────────────────────┐
              │ claude / codex / gemini / …│
              └───────────────────────────┘
```

- **Terminal plane.** The core owns a `PtyManager` (`pty.rs`) that spawns each agent in a PTY
  and streams its output to the floor that owns it (`pty_routing.rs`). The renderer talks only
  through the typed `window.cth` bridge ([`src/renderer/src/bridge/cth.ts`](../src/renderer/src/bridge/cth.ts)),
  a thin layer over Tauri's IPC, which also exposes sandboxed filesystem and git helpers. IPC
  channels are routed in `rust/app/src/main_process/mod.rs`.
- **Event plane.** `hive/` is the on-disk multi-agent layer (registry, mailboxes, tasks, memory
  files, router); `hooks.rs` runs the hook server that provider bridges POST lifecycle payloads to
  (`cth-hook` for Claude Code and Codex, `gemini-hook` for Gemini CLI, a plugin for OpenCode). The god agent orchestrates the floor;
  idle/inbox wakeups keep workers draining their mail.
- **Hives in parallel.** `harness_registry.rs` / `harness_runtime.rs` run one runtime per hive home;
  every hive-bound IPC handler resolves the sending floor's hive.
- **Providers.** Claude Code, Codex, Gemini CLI, OpenCode, or any command as a `custom`
  provider (`src/shared/agentProvider.ts`). Agents run on the user's own CLI subscriptions.
- **Local only.** No telemetry, no account, no auto-updater; the UI is English only.

## Project structure

```
rust/Cargo.toml              Cargo workspace: core, app, shared-core
rust/app/src/                Tauri 2 layer (crate `ereboard`)
  main.rs · lib.rs           entry point, Tauri builder; re-exports ereboard-core
  main_process/              boot, IPC routing, windows/tabs, floors, PTY + hive IPC, menus, power
  events.rs · ipc.rs · sync.rs   webview sink, invoke commands, sync URI scheme
rust/core/src/               core logic without Tauri (crate `ereboard-core`)
  platform.rs                seams the app plugs into: Sink (to a webview), notifier, data dirs
  pty.rs · pty_routing.rs    PTY manager, PTY → floor routing
  hive/ · hooks.rs           on-disk multi-agent layer (registry, mailboxes, tasks, router); hook server
  harness_registry.rs · harness_runtime.rs   one runtime per hive home
  control.rs                 pause / steer / halt
  roster.rs · team_store.rs  floor rosters and saved teams
  team_composer.rs           "Compose the team" and hire manifests
  worktree_storage.rs        Settings → Storage: disk usage + worktree purge
  reflect.rs                 memory.md condensation (Haiku)
  config.rs · db.rs          config.json persistence, SQLite kv store
  github.rs · git.rs · fs.rs gh issues, git and filesystem bridges
rust/DECISIONS.md            decisions (ADR) of the port from Electron
src/
  shared/                    pure TypeScript modules shared by the renderer and the tests
  renderer/
    index.html · tabs.html   floor page, tab-bar page
    src/
      bridge/                window.cth over Tauri IPC (cth.ts), drag regions, tab bar API
      App.tsx                floor layout + wiring
      design/                tokens.css · tokens.ts · global.css · theme.ts
      components/            AgentStrip, AgentDetailPanel, CommandCenterPanel, SettingsModal, …
      components/triggers/   Triggers tab (schedules, context)
      ide/ · components/git/ Monaco editor / diff, file tree, commit graph
      store/ · hooks/        zustand store, hive event loop, PTY parser
      i18n/                  react-i18next setup + the English strings (locales/en.json)
      tabs/                  tab bar renderer
      assets/                fonts/ (Geist, JetBrains Mono) + brand/logo.png
docs/                        architecture, design notes, specs and plans (docs/superpowers/)
HIVE.md · DESIGN.md          multi-agent design · visual design
docs/message-queue.md        who may type into an agent's terminal, and when
```

## Design system

The UI uses a sober Geist hairline style (dark theme by default); agents are shown as
monograms. Colours, type and spacing come from the tokens in `src/renderer/src/design/`.
[`DESIGN.md`](../DESIGN.md) documents the tokens; its pixel-art / SNES parts are historical (see
[`docs/superpowers/specs/2026-11-05-ui-perso-design.md`](superpowers/specs/2026-11-05-ui-perso-design.md)).
