# Ereboard

**Compose, fais tourner et parle à des équipes d'agents IA de code, sur ta machine.**

Ereboard est une app desktop locale (Tauri 2, cœur en Rust) qui pilote les CLI d'agents que tu as déjà
installés, avec tes propres abonnements : Claude Code, Codex, Gemini CLI et OpenCode (ou
n'importe quelle commande, en fournisseur « custom »). Tu composes l'équipe, tu répartis les rôles, tu parles à chaque agent et tu vois
son vrai terminal travailler.

- **Un étage par repo.** Chaque repo a son étage, son roster et ses équipes.
- **Composer l'équipe.** Des agents nommés, avec un rôle, embauchés par repo, et un
  agent chef qui délègue à des workers.
- **Monorepo et périmètres.** Une équipe par sous-projet.
- **Conversations et inbox.** Une vue conversation par agent, à côté du terminal (xterm + PTY).
- **Worktrees isolés.** Les agents en parallèle ne se marchent pas dessus.
- **Tâches et déclencheurs.** Un kanban de tâches partagé, des missions planifiées et des
  déclencheurs sur la taille du contexte (`/compact`, `/clear`).
- **IDE et git intégrés.** Éditeur, diff, arbre de fichiers et graphe de commits par agent.
- **Stockage.** Vue disque des worktrees et purge des worktrees sans risque.
- **Local, sans compte, sans télémétrie.** Rien ne sort de ta machine, à part ce que tes
  agents envoient à leurs propres fournisseurs.
- **Interface en anglais.** Une seule langue, les textes restent dans `en.json`.

## Démarrer

Prérequis : macOS, Windows ou Linux, **Node.js 22** et npm, une **toolchain Rust** stable
(`rustup`), les [prérequis système de Tauri](https://v2.tauri.app/start/prerequisites/)
(sur macOS : `xcode-select --install`) et au moins un CLI d'agent dans le `PATH`.

```bash
npm install
npm run dev        # lance l'app (Rust + interface avec rechargement à chaud)
```

Autres scripts :

```bash
npm run typecheck     # interface (TypeScript)
npm run test:focused  # tests node:test de l'interface et du code partagé
npm run test:rust     # tests Rust de tout le workspace
npm run test:core     # tests du cœur seul, sans compiler Tauri
npm run lint:rust     # clippy, avertissements bloquants
npm run build         # app de production et paquets de la plateforme (tauri build)
```

Le code se répartit entre `rust/core` (le cœur sans Tauri : PTY, ruches, git,
config), `rust/app` (l'app Tauri : fenêtres, menus, IPC) et `src/renderer` (l'interface React, servie dans les webviews de Tauri). `src/shared` est
partagé par l'interface et les tests. Les choix du portage depuis Electron sont dans
[`rust/DECISIONS.md`](./rust/DECISIONS.md).

## Données

Les réglages, équipes et l'historique sont dans `~/Library/Application Support/Ereboard`
sur macOS (le dossier de données de l'app selon le système ailleurs), les ruches dans
`~/ereboard`. Ce sont les mêmes dossiers que l'ancienne version Electron, reprise telle
quelle. Au premier lancement, Ereboard copie le dossier d'une installation précédente
(Gaffer) s'il en trouve un. L'original n'est pas modifié.

## Architecture

Voir [`docs/ARCHITECTURE.md`](./docs/ARCHITECTURE.md). Les specs et plans des chantiers
sont dans [`docs/superpowers/`](./docs/superpowers/).

## Licence

Code sous licence MIT, voir [`LICENSE`](./LICENSE).
