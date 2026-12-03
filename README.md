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

## Installer

L'app n'est pas signée par un compte développeur Apple ni notarisée (ni signée sous
Windows). Deux façons de l'installer : la compiler toi-même, ou télécharger un paquet et
lever l'alerte du système au premier lancement.

Dans les deux cas, il faut au moins un CLI d'agent dans le `PATH` (Claude Code, Codex,
Gemini CLI, OpenCode…).

### Option 1 : compiler (recommandé sur Mac)

Une app compilée sur ta machine s'ouvre directement : macOS ne met en quarantaine que ce
qui est téléchargé.

Prérequis : **Node.js 22** et npm, une **toolchain Rust** stable
([`rustup`](https://rustup.rs) ; sur Mac `brew install rustup` puis `rustup default stable`)
et les [prérequis système de Tauri](https://v2.tauri.app/start/prerequisites/) (sur macOS :
`xcode-select --install`).

```bash
git clone https://github.com/leekman/ereboard.git
cd ereboard
npm install
npm run build
```

Le premier build prend quelques minutes. Les paquets sortent dans
`rust/target/release/bundle/` (ou `$CARGO_TARGET_DIR/release/bundle/` si cette variable est
définie) :

- **macOS** : `macos/Ereboard.app` et `dmg/Ereboard_<version>_<arch>.dmg`. Copie l'app dans
  Applications :

  ```bash
  cp -R rust/target/release/bundle/macos/Ereboard.app /Applications/
  ```

- **Windows** : un installateur `.msi` (dans `msi/`) et un `.exe` (dans `nsis/`).
- **Linux** : un `.deb`, un `.rpm` et un `.AppImage`.

Pour mettre à jour : `git pull`, `npm install`, `npm run build`, puis recopie l'app.

### Option 2 : télécharger un paquet

Les paquets de chaque version (Mac Apple Silicon et Intel, Windows, Linux) sont publiés sur
la page [Releases](https://github.com/leekman/ereboard/releases) du dépôt, quand une version
y est publiée.

**macOS.** Ouvre le `.dmg` et glisse Ereboard dans Applications. Au premier lancement,
macOS bloque l'app (« Apple n'a pas pu vérifier… » ou « Ereboard est endommagé »). Deux
façons de la débloquer, une seule fois :

- **Réglages Système** → **Confidentialité et sécurité** : en bas, à côté du message sur
  Ereboard, clique **Ouvrir quand même**, puis confirme. Depuis macOS 15, le clic droit →
  Ouvrir ne suffit plus.
- **Ou dans le Terminal**, qui retire l'attribut de quarantaine posé par le téléchargement
  (c'est aussi la seule solution au message « endommagé ») :

  ```bash
  xattr -dr com.apple.quarantine /Applications/Ereboard.app
  ```

À refaire à chaque nouvelle version téléchargée.

**Windows.** SmartScreen affiche « Windows a protégé votre ordinateur » : clique
**Informations complémentaires**, puis **Exécuter quand même**.

**Linux.** Installe le `.deb` ou le `.rpm`, ou rends l'AppImage exécutable
(`chmod +x Ereboard_*.AppImage`) et lance-la.

## Développer

Mêmes prérequis que pour compiler (option 1).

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
