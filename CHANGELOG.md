# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Nettoyage du fork (non publié, version inchangée)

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
