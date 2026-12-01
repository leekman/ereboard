# Ereboard

**Compose, fais tourner et parle à des équipes d'agents IA de code, sur ta machine.**

Ereboard est une app desktop locale (Electron) qui pilote les CLI d'agents que tu as déjà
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

Prérequis : macOS, Windows ou Linux, **Node.js 22** et npm, une toolchain C/C++ pour
`node-pty` (sur macOS : `xcode-select --install`) et au moins un CLI d'agent dans le `PATH`.

```bash
npm install        # le postinstall recompile node-pty pour l'ABI d'Electron
npm run dev        # lance l'app avec rechargement à chaud
```

Autres scripts :

```bash
npm run typecheck     # main/preload + renderer
npm run test:focused  # tests node:test
npm run build         # build de production (electron-vite)
npm run dist:mac      # paquet macOS (dmg)
```

Si `node-pty` ne se charge plus après une mise à jour d'Electron, relance `npm install`.

## Données

Les réglages, équipes et l'historique sont dans le dossier `userData` d'Electron
(`~/Library/Application Support/Ereboard` sur macOS). Au premier lancement, Ereboard copie
le dossier d'une installation précédente (Gaffer) s'il en trouve un. L'original
n'est pas modifié.

## Architecture

Voir [`docs/ARCHITECTURE.md`](./docs/ARCHITECTURE.md). Les specs et plans des chantiers
sont dans [`docs/superpowers/`](./docs/superpowers/).

## Licence

Code sous licence MIT, voir [`LICENSE`](./LICENSE).
