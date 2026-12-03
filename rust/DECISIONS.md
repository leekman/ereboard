# Décisions du portage Rust d'Ereboard

## ADR-001: Tauri 2, renderer React conservé
Status: accepted (2026-12-02)
Context: Ereboard est une app Electron : process main Node (~17k lignes), preload (IPC), renderer React (~17k lignes, xterm, Monaco).
Decision: le backend devient une app Tauri 2 en Rust (`rust/app`). Le renderer React reste tel quel ; le preload est remplacé par un bridge (`src/renderer/src/bridge/`) qui expose la même API `window.cth` / `window.tabBar` au-dessus de l'IPC Tauri.
Consequences: aucun code UI à réécrire. Une UI 100 % Rust reste possible plus tard, en décision séparée.

## ADR-002: Périmètre
Status: accepted (2026-12-02)
Decision: toutes les fonctionnalités de la v0.4.6 sont portées. `tools/` (patchs node-pty postinstall) disparaît avec node-pty. `resources/skills/temporal/when.mjs` est une ressource livrée aux agents et reste en JS.

## ADR-003: Compatibilité libre
Status: accepted (2026-12-02)
Context: aucun utilisateur pour l'instant.
Decision: les formats sur disque (config, SQLite, roster, hive) et le protocole des hooks peuvent changer si ça simplifie le portage. On les garde par défaut, parce que c'est le moins cher, mais rien ne l'impose.

## ADR-004: Niveau d'équivalence
Status: accepted (2026-12-02)
Decision: logique pure (`src/shared`, parties pures de `src/main`) : sorties identiques aux cas enregistrés (`rust-anything diff`/`gate`). Effets de bord (pty, git, fs) : mêmes commandes lancées, mêmes fichiers écrits, avec des tests Rust tirés de `test/*.test.cjs`. Les messages d'erreur peuvent différer.

## ADR-005: Espace de travail
Status: accepted (2026-12-02)
Decision: branche `feat/rust-port`, worktree `~/code/perso/ereboard-rust`. `main` reste la référence Electron.

## ADR-006: Autonomie
Status: accepted (2026-12-02)
Decision: pas de point d'arrêt entre les vagues ; l'utilisateur a délégué le portage complet.

## ADR-007: Bascule
Status: accepted (2026-12-02)
Decision: l'app Tauri vit à côté d'Electron jusqu'à la parité ; l'utilisateur décide du switch. Electron reste dans le dépôt comme référence.

## ADR-008: IPC générique par canal
Status: accepted (2026-12-02)
Context: 112 handlers `ipcMain` nommés par canal (`pty:spawn`…) ; 5 appels `sendSync`.
Decision: une seule commande Tauri `ipc(channel, args)` qui dispatche par nom de canal, comme `ipcMain.handle`. Les événements main→renderer gardent leur nom de canal (`emit_to` vers la webview de l'étage). Les `sendSync` passent par un XHR synchrone sur le protocole custom `ereboard-sync://`. L'expéditeur (l'étage) est identifié par le label de la webview (`floor-<id>`).
Consequences: le preload se traduit mécaniquement ; les noms et payloads IPC restent ceux d'Electron.

## ADR-009: Onglets = multiwebview Tauri
Status: accepted (2026-12-02)
Decision: une fenêtre hôte = une `Window` Tauri avec une webview barre d'onglets + une webview par étage (`Window::add_child`, feature `unstable`), comme BaseWindow + WebContentsView.

## ADR-010: Crates
Status: accepted (2026-12-02)
Decision: node-pty → `portable-pty` ; better-sqlite3 → `rusqlite` (bundled) ; serveur de hooks (`node:net`) → tokio ; `child_process` git → `std::process::Command` (CLI git, comme l'original) ; crypto → `sha2`/`rand`/`uuid` ; presse-papiers, dialogues, notifications, ouverture externe, login item → plugins Tauri officiels.

## ADR-011: Logique partagée
Status: accepted (2026-12-02)
Decision: `src/shared` est porté via rust-anything (`rust/shared-rs`, napi, pour diff/gate). L'app consomme le même `port.rs` via `rust/shared-core` (crate lib pure qui inclut les sources de shared-rs par `#[path]`), pour ne pas lier napi dans le binaire. Le renderer garde ses propres modules TS `src/shared`.

## ADR-012: Entrées hors type TS = écarts connus
Status: accepted (2026-12-02)
Context: `record` génère des entrées qui violent le type TS (ex. `derivePlan("x")`, `foldConversation([...], {})` alors qu'un tableau est attendu). JS les tolère ; le port Rust typé (`Vec<Value>`) les refuse avant d'entrer dans la fonction. 21 cas (`foldConversation`, `derivePlan`, `findAgentMentions`).
Decision: ces cas vont dans `known-diffs.jsonl` avec cette raison, au lieu d'affaiblir les signatures en `Value`. Décision prise par délégation (ADR-006).
Consequences: un appelant Rust ne peut pas produire ces entrées ; le renderer garde son TS.

## ADR-013: Données séparées de l'app Electron pendant la cohabitation
Status: superseded by ADR-014 (2026-12-03)
Context: l'app Tauri utilisait le même userData (`~/Library/Application Support/Ereboard`) et le même dossier de hives (`~/ereboard`) que l'app Electron, que l'utilisateur garde comme référence (ADR-007).
Decision: la version Rust utilise `…/Ereboard-rs` et `~/ereboard-rs`. Elle repart d'un onboarding vierge.
Consequences: aucune des deux apps ne peut abîmer les données de l'autre. À la bascule, on revient aux noms d'origine (ou on migre), au choix de l'utilisateur.

## ADR-014: Bascule — Electron retiré, l'app Rust reprend ses données
Status: accepted (2026-12-03)
Context: recette manuelle de l'app Tauri terminée ; l'utilisateur juge le portage réussi et demande de retirer Electron.
Decision: le code Electron (`src/main`, `src/preload`, electron-vite, electron-builder, node-pty, better-sqlite3) est supprimé. L'app Rust reprend `~/Library/Application Support/Ereboard` et `~/ereboard` (choix de l'utilisateur), dont le format est celui du code porté ; une config Electron réelle relue puis réécrite par l'app Rust ressort identique.
Consequences: une seule app ; `Ereboard-rs` et `~/ereboard-rs` ne servent plus (données de recette, à supprimer à la main). Les commentaires « port of src/main/… » renvoient à l'historique git.

## ADR-015: Workspace Cargo — le cœur sort de l'app Tauri
Status: accepted (2026-12-03)
Context: `rust/app` était un seul crate ; tester de la logique pure demandait d'avoir compilé Tauri, et rien n'empêchait un module du cœur d'importer `tauri`. L'étude (sans code) a montré que le cœur ne touchait déjà Tauri que via `platform` (trait `Sink`, `Notifier` injecté).
Decision: `rust/Cargo.toml` devient un workspace (`core`, `app`, `shared-core` ; `shared-rs` exclu, il garde son lock). `ereboard-core` (`rust/core`) reçoit tous les modules sauf `main_process`, `events`, `ipc`, `sync`, `lib.rs` (`run`) et `main.rs`, qui restent dans `ereboard` (`rust/app`). L'app ré-exporte le cœur (`pub use ereboard_core::*`), donc `crate::config` etc. résolvent comme avant dans `main_process`.
Consequences: le compilateur interdit Tauri dans le cœur (il n'en dépend pas). `npm run test:core` teste le cœur sans compiler Tauri ; `test:rust` et `lint:rust` couvrent tout le workspace (les 14 tests de `shared-core` tournent désormais). Gain mesuré au quotidien modeste (la recompilation incrémentale était déjà ~3 s) ; le gain net est sur un build à froid du cœur. Un `Cargo.lock` unique à la racine de `rust/`.
