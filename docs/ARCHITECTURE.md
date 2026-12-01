# Architecture and project structure

_The contributor's map. Start here before your first pull request._

## Architecture

One window per host, one **floor** per repo. A host is a native `BaseWindow` holding a tab bar
and one `WebContentsView` per floor (`src/main/hostWindow.ts`); each floor is a React renderer
bound to one repo and to that repo's hive. Two data planes feed each floor:

```
┌──────────────────────────────────────────────────────────────────┐
│ Host window (BaseWindow) — tab bar (src/renderer/tabs)            │
│ ┌──────────────────────────────────────────────────────────────┐ │
│ │ Floor (WebContentsView, React)                               │ │
│ │  agent column │ agent panel: terminal (xterm.js) + Command   │ │
│ │  (AgentStrip) │ Center tabs, IDE / git panes, settings       │ │
│ └───────▲──────────────────────────────▲───────────────────────┘ │
└─────────┼ hook events / hive state     ┼ pty bytes / fs / git ────┘
          │ IPC (contextBridge: window.cth)
   ┌──────┴──────────┐            ┌──────┴─────────────┐
   │  Event plane    │            │  Terminal plane    │
   │  hooks / hive   │            │  node-pty PTYs     │
   │  router + god   │            │  + fs + git        │
   └──────▲──────────┘            └──────▲─────────────┘
          │ hook payloads                │ stdin / stdout
          └──────────┬───────────────────┘
              ┌──────┴────────────────────┐
              │ claude / codex / gemini / …│
              └───────────────────────────┘
```

- **Terminal plane.** The main process owns a `PtyManager` (`pty.ts`) that spawns each agent as a
  `node-pty` process and streams its output to the floor that owns it. The renderer talks only
  through the typed `window.cth` bridge ([`src/preload/index.ts`](../src/preload/index.ts)), which
  also exposes sandboxed filesystem and git helpers.
- **Event plane.** `hive.ts` is the on-disk multi-agent layer (registry, mailboxes, tasks, memory
  files, router); `hooks.ts` runs the hook server that provider bridges POST lifecycle payloads to
  (`cth-hook` for Claude Code and Codex, `gemini-hook` for Gemini CLI, a plugin for OpenCode). The god agent orchestrates the floor;
  idle/inbox wakeups keep workers draining their mail.
- **Hives in parallel.** `harnessRegistry.ts` / `harnessRuntime.ts` run one runtime per hive home;
  every hive-bound IPC handler resolves the sending floor's hive (`runtimeForSender`).
- **Providers.** Claude Code, Codex, Gemini CLI, OpenCode, or any command as a `custom`
  provider (`src/shared/agentProvider.ts`). Agents run on the user's own CLI subscriptions.
- **Local only.** No telemetry, no account, no auto-updater; the UI is English only.

## Project structure

```
src/
  main/                      Electron main process (Node)
    index.ts                 app lifecycle, menus, IPC handlers, quit guard
    hostWindow.ts · floors.ts · tabModel.ts   host windows, floor ↔ repo binding, tabs
    harnessRegistry.ts · harnessRuntime.ts    one runtime per hive home
    pty.ts · ptyRouting.ts   node-pty manager, PTY → floor routing
    hive.ts                  on-disk multi-agent layer (registry, mailboxes, tasks, router)
    hooks.ts · control.ts    hook server + provider shims; pause / steer / halt
    roster.ts · teamStore.ts floor rosters and saved teams
    teamComposer.ts          "Compose the team" and hire manifests
    worktreeStorage.ts       Settings → Storage: disk usage + worktree purge
    reflect.ts               memory.md condensation (Haiku)
    config.ts · db.ts        config.json persistence, SQLite kv store
    github.ts · git.ts · fs.ts   gh issues, git and filesystem bridges
  preload/                   contextBridge → typed window.cth (index.ts), tab bar API (tabs.ts)
  shared/                    pure modules shared by main, preload and renderer
  renderer/
    index.html · tabs.html   floor page, tab-bar page
    src/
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
