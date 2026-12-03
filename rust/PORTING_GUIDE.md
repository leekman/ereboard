# Guide de portage de `src/main` (modules feuilles)

> Historique : le portage est terminé et `src/main` a été supprimé (ADR-014). Le code d'origine reste dans l'historique git.

À lire par chaque agent avant de porter un module de `src/main/*.ts` vers `rust/core/src/*.rs` (ou `rust/app/src/main_process/` pour la couche Tauri).

## Règles
1. **Un fichier TS = un fichier Rust** du même nom en snake_case (`worktreeStorage.ts` → `worktree_storage.rs`). Le fichier existe déjà, il contient une ligne de doc : remplis-le.
2. **Garde le comportement, bugs compris**, et la structure de l'original (mêmes fonctions, mêmes noms en snake_case, mêmes branches d'erreur). Ne réécris pas en mieux. Note les bugs repérés dans le rapport.
3. **Types** : interfaces TS → `struct` serde avec `#[serde(rename_all = "camelCase")]`. Les champs optionnels deviennent `Option<T>` avec `#[serde(skip_serializing_if = "Option::is_none")]`. Les unions de littéraux deviennent des enums serde (`rename_all` adapté). Ces structs passent tels quels au renderer en JSON : les noms de champs doivent correspondre au TS.
4. **Chemins** : `crate::path_util` reproduit `node:path` (`resolve`, `join`, `relative`, `normalize`, `basename`, `dirname`, `extname`, `escapes`). N'utilise pas `Path::join` quand l'original appelle `path.join`/`resolve`.
5. **Electron** : jamais d'import Tauri dans un module feuille. Utilise `crate::platform` :
   - `user_data_dir()` remplace `app.getPath('userData')` ;
   - `home_dir()` ;
   - `is_packaged()` ;
   - `notify(title, body)` remplace `new Notification` ;
   - le trait `Sink` (`id`, `send(channel, payload)`, `is_destroyed`) remplace `WebContents`, sous la forme `SinkRef = Arc<dyn Sink>` ;
   - `RecordingSink` sert aux tests.
6. **Logique partagée** : `shared_core::port::*` est le port de `src/shared/*` (snake_case, mêmes signatures que `rust/shared-rs/src/port.rs`). Elle est portée EN PARALLÈLE : certaines fonctions peuvent encore paniquer (`unimplemented!`). Appelle-les quand même. Si un test en dépend, marque-le `#[ignore = "attend shared-core: <fn>"]`. Les constantes TS (`HIRE_LIMITS`, `MCP_CATALOG`…) ne sont pas exportées par shared-core : recopie-les dans ton module avec un commentaire `// miroir de src/shared/<x>.ts`.
7. **Déjà porté, à réutiliser** : `crate::fs::{expand_tilde, canonical_path, normalize_hive_home}`, `crate::project_info::{ProjectInfo, project_block, worktree_cwd}`.
8. **Async** : `child_process.spawn` et `fs/promises` deviennent des fonctions synchrones (`std::process::Command`, `std::fs`), sauf quand l'original dépend de la concurrence (streaming, timers). Pour les timers et les tâches de fond, utilise `tokio` (runtime `full`). Le code d'orchestration appellera les fonctions bloquantes via `tokio::task::spawn_blocking`.
9. **Erreurs** : là où l'original renvoie `{ ok: false, error }`, renvoie la même forme. Là où il lève, renvoie `Result<_, String>` (ou `anyhow`). Pas d'`unwrap`/`expect` sur une erreur possible. Pas d'`unsafe`, sauf FFI indispensable (signaux : préfère `libc::kill` avec un commentaire `// SAFETY:`).
10. **Tests** : porte en tests Rust (`#[cfg(test)] mod tests` dans le fichier) les assertions de `test/*.test.cjs` qui chargent ton module (`grep -l "src/main/<x>.ts" test/`). Utilise `tempfile` pour le disque. Un module sans test d'origine reçoit au moins des tests sur ses branches principales.
11. **Dépendances** : déjà présentes dans `rust/core/Cargo.toml` et `rust/app/Cargo.toml` : serde, serde_json (preserve_order), tokio, anyhow, thiserror, parking_lot, once_cell, dirs, regex, sha2, hex, rand, uuid, chrono, log, portable-pty, rusqlite (bundled), reqwest (blocking, rustls, json), libc, walkdir, base64, which, tempfile (dev). S'il en faut une autre, `cargo add` dans `rust/app`, et signale-la.
12. **Qualité** : `cargo clippy --lib --tests -- -D warnings` et `cargo test --lib` doivent passer, et `cargo fmt` doit être appliqué. Ne touche à aucun fichier hors de ton périmètre, sauf `Cargo.toml` pour les dépendances.
