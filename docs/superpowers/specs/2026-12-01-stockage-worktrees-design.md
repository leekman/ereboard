# Stockage des worktrees : vue et purge

## Pourquoi

Les worktrees des agents s'accumulent dans `~/ereboard/<harness>/worktrees` sans que rien ne le montre. Le 2026-12-01, 73 worktrees pesaient 39 Go, nettoyés à la main dans le terminal. Le ménage automatique actuel ne couvre que les workers temporaires, et sa liste de worktrees mis de côté vit en mémoire : un redémarrage l'oublie. Les agents nommés (équipes) n'en ont aucun.

But : voir dans l'app la place prise, et pouvoir faire le ménage sans risque d'un clic.

## Objectifs

- Un onglet **Stockage** dans les Réglages : poids total, puis chaque harness avec son poids et ses worktrees (taille, agent, branche, état).
- Un bouton **Purger les worktrees sans risque**.
- Une suppression ligne par ligne pour les autres cas, avec une confirmation qui dit ce qui sera perdu.

## Non-objectifs

- Pas de purge automatique (option possible plus tard).
- Pas de suppression des branches git : `git worktree remove` les laisse dans le repo.
- Pas de nettoyage des dossiers de hive, des logs ou des sessions Claude/Codex.

## Anti-objectifs

- Perdre du travail sans que l'utilisateur l'ait vu et confirmé.
- Toucher au dossier d'un agent en cours d'exécution.
- Figer l'app pendant le calcul des tailles.

## États d'un worktree

| État | Signification | Purge globale | Suppression unitaire |
|---|---|---|---|
| Sans risque | propre, et HEAD déjà intégré à la branche de base | oui | sans confirmation |
| Commits non mergés | propre, mais HEAD a des commits absents de la base (la branche reste) | non | confirmation : « N commits restent sur la branche X » |
| Modifications non commitées | fichiers modifiés ou non suivis (hors `node_modules`) | non | confirmation : « N fichiers modifiés seront perdus » |
| Agent actif | un terminal vivant tourne dans ce dossier | non | désactivée |
| Orphelin | dossier présent mais plus enregistré comme worktree par git | oui | sans confirmation |

## Approches envisagées

- **A. Onglet Stockage dans les Réglages (retenue).** Un seul endroit, vue globale de tous les harness, y compris ceux des étages fermés, qui sont ceux qui s'accumulent.
- B. Indicateur par étage (en-tête d'onglet ou Command Center) : visible en permanence, mais les étages fermés n'apparaissent nulle part.
- C. Purge automatique au démarrage : zéro effort, mais pas de visibilité, et les cas à risque s'accumulent sans bruit.

## Comment (décidé)

- **Main process** : un module `worktreeStorage.ts` et deux IPC.
  - `storage:scan` liste les harness, c'est-à-dire les dossiers de `~/ereboard` plus les valeurs de `config.repoHarnesses`, sans doublon. Pour chacun, il donne le poids total et ses worktrees : chemin, taille, branche, état, nombre de commits non mergés et de fichiers modifiés.
  - `storage:remove` supprime une liste de chemins. Il revérifie l'état juste avant chaque suppression, et refuse celles qui ne sont pas confirmées comme à risque. Il passe par `removeWorktree` (`src/main/git.ts`), puis par un `git worktree prune` du repo d'origine.
- **Tailles** : calculées de façon asynchrone à l'ouverture de l'onglet (`du -sk` ou un parcours en parallèle), jamais en tâche de fond. Un bouton « Actualiser » relance le calcul.
- **Réutilisation** : la logique d'état part de `worktreeHasUnintegratedWork` et `worktreeIsGcSafe` (`src/main/git.ts`).
- **Agent actif** : déterminé à partir des PTY vivants (leur cwd) de tous les runtimes.

## Laissé au développeur

- **Branche de base** d'un worktree d'agent nommé : elle n'est pas enregistrée. Proposition : HEAD est « intégré » s'il est contenu dans la branche par défaut du repo (`origin/HEAD`, sinon `main` ou `master`) ou dans sa branche courante.
- **`node_modules`** : ignoré pour l'état « modifications non commitées ». Les agents y mettent souvent un lien, et ce n'est pas du travail.
- Présentation exacte de l'onglet, chaînes i18n en/ar/zh-CN, tests unitaires de la classification des états avec des repos git temporaires.
