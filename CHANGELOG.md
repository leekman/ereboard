# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.5.0] - 2026-12-03

Première version publiée d'Ereboard. Paquets non signés : voir « Installer » dans le README.

### Portage en Rust

- **Ereboard tourne sur Tauri 2 avec un cœur en Rust** (workspace `rust/` : `rust/core` sans
  Tauri, `rust/app` pour la couche Tauri) ; Electron est retiré
  (processus principal, preload, electron-vite, electron-builder, node-pty, better-sqlite3).
  L'interface React est inchangée.
- Les données restent au même endroit (`~/Library/Application Support/Ereboard`, `~/ereboard`)
  et sont reprises telles quelles.
- Corrigé au passage : chaque fenêtre rouvre à sa place ; un seul agent principal quand deux
  étages d'une ruche se restaurent, et son terminal s'affiche dans les deux ; un étage qui
  rejoint un agent en cours voit tout de suite son écran ; socket des hooks valide sur un chemin
  de ruche long.
- Scripts : `npm run dev`, `npm run build`, `npm run test:rust`, `npm run test:core`,
  `npm run lint:rust`.

### Nettoyage du fork

- Code mort, dépendances et restes du fork supprimés ; MemPalace, knowledge graph,
  intégrations REST, clés BYOK, deep link hire, suivi des coûts, télémétrie et circuit
  breaker retirés. Fournisseurs : Claude Code, Codex, Gemini CLI, OpenCode et custom.
- Interface en anglais uniquement : locales chinoise et arabe, sélecteur de langue et
  support RTL/arabe (UI et terminaux) retirés.
- Derniers textes en dur (périmètre, équipes connues, barre de titre, état vide)
  passés dans `en.json` et traduits ; vocabulaire « office » remplacé par « floor ».
- Clés anciennes de `config.json` toujours ignorées au chargement.

### Changed

- **Ereboard is a standalone app.** Its own name, app id (`dev.ereboard.app`) and logo. Analytics, the auto-updater and the remote hire catalog are gone;
  data from an earlier install is copied over on first launch.
- **Floors open as tabs.** Each floor lives in a tab of a single window, tabs are restored and
  grouped on relaunch, and a tab shows a badge while an agent is waiting on you.
- **A floor is a repo.** Opening a floor points it at a repository, and the team is composed for
  that repo (or for a scope inside a monorepo).
- **Hives run in parallel.** Several floors can run their hive at the same time.
- **The orchestrator is called Durin** by default (still renamable), tagged "lead" on its card.
  Inherited names are gone from the app, the prompts and the docs: harnesses now live in
  `~/ereboard`, hire manifests use the `ereboard/hire@1` spec, the CLI hooks are registered as
  `ereboard-hive`, and the bundled skills are `eb-audit`, `eb-fetch-summarize` and `eb-hive-sync`.
