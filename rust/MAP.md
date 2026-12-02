# Carte du portage Rust d'Ereboard

Objectif : app Tauri 2 en Rust (`rust/app`), renderer React conservé (ADR-001). Décisions : [DECISIONS.md](DECISIONS.md). Règles : [RULES.md](RULES.md). Guide : [PORTING_GUIDE.md](PORTING_GUIDE.md). Garde-fous : `rust/tools/agent-env.sh`, `rust/tools/memguard.sh`.

## Unités

| Unité | Cible | État |
|---|---|---|
| `src/shared/` (73 fonctions backend) | `rust/shared-rs` (rust-anything) + `rust/shared-core` | done — gate vert, 13812/13812 (21 known-diffs, ADR-012) |
| Bridge renderer (preload) | `src/renderer/src/bridge/` | done — typecheck + build web |
| fs, git, project_info, subprojects, floors, harness_key/registry, repo_harness, worktree_storage/deps, github, fetch_text, skills | `rust/app/src/` | done |
| config, db, roster, roster_migration, team_store, team_composer, legacy_user_data, tab_model, floor_layout/open/close | `rust/app/src/` | done |
| proc_kill, pty_env/routing/teardown, shell_env, pty, transcript, conversation, claude_background, node/cli_install, worker_launch/wake, hidden_claude, reflect | `rust/app/src/` | done |
| hive, control, agent_keys, hive_move, mission_targets | `rust/app/src/` | done — golden à l'octet |
| hooks, closing_time, harness_runtime | `rust/app/src/` | done |
| `index.ts` 1/2 : état, fenêtres/onglets, IPC hors runtime | `rust/app/src/main_process/` | done |
| `index.ts` 2/2 : ptys, hive IPC, runtimes, missions, heartbeat, triggers, workers, closing time, reset, power | `rust/app/src/main_process/` | done — 111/111 canaux du bridge routés, 16/16 événements émis |
| Lancement réel + recette manuelle | — | en cours (2026-12-02), liste dans ECARTS.md |
| Packaging (`tauri build`), retrait Electron | — | open (décision utilisateur, ADR-007) |

## Hors périmètre
`tools/` (patchs node-pty), `resources/skills/temporal/when.mjs` (reste JS), fonctions shared propres au renderer.
