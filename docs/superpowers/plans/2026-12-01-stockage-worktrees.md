# Stockage des worktrees — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Un onglet « Stockage » dans les Réglages qui montre le poids de chaque harness et de ses worktrees, avec une purge sans risque et une suppression unitaire confirmée.

**Architecture:** Un module main `src/main/worktreeStorage.ts` (classification git, tailles, suppression revérifiée) exposé par deux IPC (`storage:scan`, `storage:remove`). Un composant renderer `StorageSettings.tsx` branché comme 7e section de `SettingsModal`. La mise en forme des tailles vit dans `src/shared/formatBytes.ts`.

**Tech Stack:** Electron (main + preload `window.cth`), React, TypeScript, i18next (en/ar/zh-CN), `node --test` avec `test/load-ts.cjs`, git CLI.

**Spec:** `docs/superpowers/specs/2026-12-01-stockage-worktrees-design.md`

## Global Constraints

- Node 22 (nvm) pour `npm install`, les tests et `npm run dev`.
- Jamais de calcul de taille en tâche de fond : seulement à l'ouverture de l'onglet et sur « Actualiser ».
- La purge globale ne supprime que les états `safe` et `orphan`.
- `dirty` et `unmerged` ne se suppriment que si le chemin figure dans `confirmed`. `active` ne se supprime jamais.
- L'état est revérifié dans le main juste avant chaque suppression ; l'état envoyé par le renderer n'est jamais cru.
- Les branches git ne sont jamais supprimées.
- `node_modules` est ignoré pour l'état `dirty`.
- Toute chaîne visible passe par i18n, avec des clés présentes dans en, ar et zh-CN.

## Review Focus

- Worktree verrouillé (`git worktree lock`) : la suppression d'un worktree `safe` ne doit pas échouer en silence. Elle doit finir supprimée (fallback `rm` + `prune`) ou apparaître dans `refused` avec une raison. → test dans Task 2.
- Un agent démarre entre le scan et le clic : il est revérifié `active` et refusé. → test dans Task 2.
- Dépôt d'origine supprimé ou déplacé (`gitdir` pointe vers un chemin absent) : l'état est `orphan` et la suppression se fait par `rm`. → tests dans Task 1 et Task 2.
- Harness sans dossier `worktrees`, ou `repoHarnesses` pointant vers un dossier absent : ignoré sans planter. → test dans Task 1.
- Un chemin hors d'un `<harness>/worktrees/` envoyé à `storage:remove` : refusé. Garde-fou contre la suppression arbitraire. → test dans Task 2.

---

### Task 1: Scan et classification

**Files:**
- Create: `src/main/worktreeStorage.ts`
- Create: `src/shared/formatBytes.ts`
- Test: `test/worktree-storage.test.cjs`, `test/format-bytes.test.cjs`

**Interfaces:**
- Produces (dans `src/main/worktreeStorage.ts`) :
  ```ts
  export type WorktreeState = 'safe' | 'unmerged' | 'dirty' | 'active' | 'orphan';
  export interface WorktreeEntry {
    path: string; name: string; repo: string | null; branch: string | null;
    state: WorktreeState; aheadCount: number; dirtyCount: number; sizeBytes: number;
  }
  export interface HarnessEntry { home: string; name: string; sizeBytes: number; worktrees: WorktreeEntry[] }
  export interface StorageScan { totalBytes: number; harnesses: HarnessEntry[] }
  export function harnessHomes(parent: string, repoHarnesses: Record<string, string>): string[];
  export function isInside(child: string, parent: string): boolean;
  export async function dirSizeBytes(p: string): Promise<number>;
  export async function classifyWorktree(wtPath: string, liveCwds: string[]): Promise<Omit<WorktreeEntry, 'sizeBytes'>>;
  export async function scanStorage(homes: string[], liveCwds: string[]): Promise<StorageScan>;
  ```
- Produces (dans `src/shared/formatBytes.ts`) : `export function formatBytes(n: number): string`.

Règles de `classifyWorktree`, dans l'ordre de priorité :
1. `orphan` : pas de fichier `<wt>/.git`, ou son `gitdir:` pointe vers un dossier absent. `repo` vaut alors `null`.
2. `active` : un `liveCwds` est égal à `wtPath` ou se trouve dedans (`isInside`, comparaison sur chemins résolus avec `realpath` quand ils existent).
3. `dirty` : `git status --porcelain` dont les lignes, après filtrage de tout chemin dont un segment est `node_modules`, sont non vides. `dirtyCount` = nombre de lignes restantes.
4. `unmerged` : HEAD n'est ancêtre (`git merge-base --is-ancestor HEAD <base>`) d'aucune base existante. Bases candidates : la cible de `origin/HEAD`, `main`, `master`, et la branche courante du repo principal. `aheadCount` = minimum de `rev-list --count <base>..HEAD` sur les bases existantes.
5. Sinon `safe`.

`repo` = racine du repo principal, déduite du `gitdir:` (`…/<repo>/.git/worktrees/<n>` → `<repo>`). `branch` = `rev-parse --abbrev-ref HEAD`, ou `null` si HEAD est détaché.

`harnessHomes` renvoie les sous-dossiers de `parent`, plus les valeurs de `repoHarnesses`, sans doublon, en gardant seulement les dossiers existants, triés.

`scanStorage` : pour chaque home, il liste `<home>/worktrees/*` (dossiers uniquement), classifie et mesure chaque worktree, mesure le home entier, puis trie les worktrees par taille décroissante et les harness par taille décroissante. Les worktrees sont traités 4 à la fois au maximum.

`dirSizeBytes` : `du -sk <p>` via `spawn` (×1024), avec un repli sur un parcours récursif en `lstat` (sans suivre les liens) si `du` échoue.

- [ ] **Step 1: Écrire les tests qui échouent**

`test/format-bytes.test.cjs` :
```js
assert.equal(formatBytes(0), '0 B');
assert.equal(formatBytes(1536), '1.5 KB');
assert.equal(formatBytes(3 * 1024 ** 3), '3.0 GB');
assert.equal(formatBytes(512 * 1024 ** 2), '512 MB');
```
(Une décimale en dessous de 10, aucune au-dessus ; unités B, KB, MB, GB, TB en base 1024.)

`test/worktree-storage.test.cjs`, avec un helper qui crée un repo temporaire (`git init -b main`, un commit) et des worktrees via `git worktree add <h>/worktrees/<n> -b <n> main` :
- `classifies a clean merged worktree as safe` → `state === 'safe'`, `branch === 'w1'`, `repo === <repo realpath>`.
- `a commit not on main makes it unmerged` → `state === 'unmerged'`, `aheadCount === 1`.
- `a merged branch is safe again` : après `git merge w2` dans le repo → `safe`.
- `an untracked file makes it dirty, node_modules does not` : un `node_modules/x` seul → `safe` ; puis `a.txt` → `dirty`, `dirtyCount === 1`.
- `a live terminal inside it makes it active, even if dirty` : `liveCwds = [path.join(wt, 'sub')]` → `active`.
- `a worktree whose repo is gone is an orphan` : supprimer le repo → `orphan`, `repo === null`.
- `a plain folder without .git is an orphan`.
- `harnessHomes merges, dedupes and skips missing folders` : parent avec `a/`, `b/`, `repoHarnesses = { x: <parent>/a, y: '/nope' }` → `[<parent>/a, <parent>/b]`.
- `scanStorage sorts by size and tolerates a harness without worktrees` : deux homes, dont un sans `worktrees/` → deux entrées ; celle sans worktrees a `worktrees: []` ; `totalBytes` = somme des `sizeBytes` des harness.

- [ ] **Step 2: Lancer les tests pour vérifier qu'ils échouent**

Run: `node --test test/worktree-storage.test.cjs test/format-bytes.test.cjs`
Expected: FAIL (modules introuvables).

- [ ] **Step 3: Implémenter `formatBytes` et `worktreeStorage.ts` selon les interfaces et règles ci-dessus**

Les appels git passent par un `git(cwd, args)` local au module, basé sur `spawn('git', …)`, qui renvoie `{ ok, stdout }` (même forme que `runGit` dans `src/main/git.ts` ; exporter `runGit` depuis `git.ts` et le réutiliser est acceptable).

- [ ] **Step 4: Lancer les tests pour vérifier qu'ils passent**

Run: `node --test test/worktree-storage.test.cjs test/format-bytes.test.cjs`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/main/worktreeStorage.ts src/shared/formatBytes.ts test/worktree-storage.test.cjs test/format-bytes.test.cjs
git commit -m "feat(stockage): scan et classification des worktrees"
```

### Task 2: Suppression revérifiée

**Files:**
- Modify: `src/main/worktreeStorage.ts`
- Test: `test/worktree-storage.test.cjs`

**Interfaces:**
- Consumes: `classifyWorktree`, `isInside`, `harnessHomes` (Task 1).
- Produces:
  ```ts
  export interface RemoveResult { removed: string[]; refused: Array<{ path: string; reason: 'active' | 'needs-confirmation' | 'outside-harness' | 'failed' }> }
  export async function removeWorktrees(
    paths: string[],
    opts: { homes: string[]; confirmed: string[]; liveCwds: string[] }
  ): Promise<RemoveResult>;
  ```

Pour chaque chemin, séquentiellement :
- `outside-harness` s'il n'est pas un enfant direct d'un `<home>/worktrees` de `opts.homes`.
- Sinon il reclassifie : `active` → refusé ; `dirty`/`unmerged` absent de `confirmed` → `needs-confirmation`.
- Sinon il supprime :
  - si `repo` est connu : `git -C <repo> worktree remove --force --force <path>` ;
  - en cas d'échec, ou si l'état est `orphan` : `fs.rm(path, { recursive: true, force: true })` ;
  - puis `git -C <repo> worktree prune` quand `repo` est connu.
- `failed` si le dossier existe encore à la fin.

- [ ] **Step 1: Écrire les tests qui échouent**

- `removes a safe worktree and prunes the repo` → `removed` contient le chemin, le dossier n'existe plus, `git worktree list` du repo ne le mentionne plus, et la branche existe toujours (`git rev-parse --verify w1` réussit).
- `refuses dirty and unmerged without confirmation, removes them with it` → `refused` contient deux `needs-confirmation` ; un second appel avec `confirmed` = les deux chemins les supprime.
- `never removes an active worktree, even confirmed` → `refused: [{ reason: 'active' }]`, le dossier existe toujours.
- `removes a locked safe worktree` : `git worktree lock` avant l'appel → supprimé.
- `removes an orphan whose repo is gone` → supprimé par `rm`.
- `refuses a path outside the harness worktrees folder` : `homes = [h]`, chemin = `<h>/hive` → `outside-harness`, le dossier existe toujours.

- [ ] **Step 2: Lancer les tests pour vérifier qu'ils échouent**

Run: `node --test test/worktree-storage.test.cjs`
Expected: FAIL (`removeWorktrees` is not a function).

- [ ] **Step 3: Implémenter `removeWorktrees` selon les règles ci-dessus**

- [ ] **Step 4: Lancer les tests pour vérifier qu'ils passent**

Run: `node --test test/worktree-storage.test.cjs`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/main/worktreeStorage.ts test/worktree-storage.test.cjs
git commit -m "feat(stockage): suppression revérifiée des worktrees"
```

### Task 3: IPC et preload

**Files:**
- Modify: `src/main/index.ts` (à côté de `ipcMain.handle('git:worktrees', …)`, vers la ligne 3704)
- Modify: `src/preload/index.ts` (à côté de `gitWorktrees`, vers la ligne 652)

**Interfaces:**
- Consumes: `harnessHomes`, `scanStorage`, `removeWorktrees` (Tasks 1-2) ; `readConfig().repoHarnesses` ; `ptyManager.list()` (le champ `cwd` de chaque PTY vivant, **tous runtimes confondus**) ; le dossier parent `join(homedir(), 'ereboard')`, déjà utilisé comme `defaultParent` vers la ligne 4057 (l'extraire en constante `HARNESS_PARENT` et la réutiliser aux deux endroits).
- Produces (`window.cth`) :
  ```ts
  storageScan(): Promise<StorageScan | { error: string }>;
  storageRemove(paths: string[], confirmed: string[]): Promise<RemoveResult | { error: string }>;
  ```
  Canaux : `storage:scan`, `storage:remove`. Les types `StorageScan` et `RemoveResult` sont importés depuis `src/main/worktreeStorage.ts` dans le preload (`import type`).

- [ ] **Step 1: Ajouter les deux handlers**

Ils valident les arguments (`paths` et `confirmed` sont des tableaux de chaînes, sinon `{ error: 'invalid args' }`), calculent `homes` et `liveCwds` à chaque appel, et attrapent toute exception en `{ error: String(e) }`.

- [ ] **Step 2: Exposer `storageScan` et `storageRemove` dans le preload**

- [ ] **Step 3: Vérifier le typage**

Run: `npm run typecheck`
Expected: aucune erreur.

- [ ] **Step 4: Commit**

```bash
git add src/main/index.ts src/preload/index.ts
git commit -m "feat(stockage): IPC storage:scan et storage:remove"
```

### Task 4: Onglet Stockage

**Files:**
- Create: `src/renderer/src/components/StorageSettings.tsx`
- Modify: `src/renderer/src/components/SettingsModal.tsx` (type `Section`, `NAV_SECTIONS`, `NAV_SECTION_KEYS`, rendu vers la ligne 917)
- Modify: `src/renderer/src/i18n/locales/en.json`, `ar.json`, `zh-CN.json`
- Test: `test/storage-settings-i18n.test.cjs`

**Interfaces:**
- Consumes: `window.cth.storageScan`, `window.cth.storageRemove` (Task 3) ; `formatBytes` (Task 1).
- Produces: la section `'Storage'` (ajoutée en dernier dans `NAV_SECTIONS`) et le composant `export function StorageSettings(): JSX.Element`.

Comportement :
- **Au montage** : appel de `storageScan()`, avec un état de chargement (« Mesure en cours… ») puis l'affichage.
- **En-tête** : le total (`formatBytes(totalBytes)`), le bouton « Actualiser », et le bouton « Purger les worktrees sans risque » avec le nombre et le poids concernés (`safe` + `orphan`). Le bouton est désactivé quand ce nombre vaut 0. Il appelle `storageRemove(paths, [])` puis relance le scan.
- **Par harness** : le nom, le poids et le nombre de worktrees, en bloc repliable (déplié s'il a des worktrees).
- **Par worktree** : nom, branche, taille et badge d'état, plus un bouton « Supprimer » :
  - `safe` et `orphan` : suppression directe ;
  - `dirty` et `unmerged` : premier clic → le bouton devient « Confirmer » avec le texte de perte (`dirtyCount` fichiers / `aheadCount` commits sur la branche), second clic → `storageRemove([path], [path])` ;
  - `active` : bouton désactivé, avec une infobulle.
- **Après une suppression** : un message résumant `removed` et `refused` (motif traduit), puis un nouveau scan.

Clés i18n (sous `settings.storage.*`, plus `settings.nav.storage`) :
- `title`, `intro`, `measuring`, `total`, `refresh`, `purgeSafe` (avec `{{count}}` et `{{size}}`), `nothingToPurge`, `empty` ;
- `state.safe`, `state.unmerged`, `state.dirty`, `state.active`, `state.orphan` ;
- `delete`, `confirm`, `lossDirty` (`{{count}}`), `lossUnmerged` (`{{count}}`, `{{branch}}`), `activeHint` ;
- `refused.active`, `refused.needsConfirmation`, `refused.outsideHarness`, `refused.failed`, `result` (`{{removed}}`, `{{refused}}`).

- [ ] **Step 1: Écrire le test qui échoue**

`test/storage-settings-i18n.test.cjs` : pour chaque locale `en`, `ar`, `zh-CN`, toutes les clés ci-dessus existent et sont des chaînes non vides ; `purgeSafe` contient `{{count}}` et `{{size}}` ; `lossUnmerged` contient `{{branch}}`.

- [ ] **Step 2: Lancer le test pour vérifier qu'il échoue**

Run: `node --test test/storage-settings-i18n.test.cjs`
Expected: FAIL (clé `settings.nav.storage` absente).

- [ ] **Step 3: Ajouter les chaînes en/ar/zh-CN, le composant et la section**

Le style suit les autres sections (constantes `sectionHead`, `sectionRule` du modal, variables `--cth-*`).

- [ ] **Step 4: Lancer tous les tests et le typecheck**

Run: `node --test test/*.test.cjs && npm run typecheck`
Expected: 0 échec, aucune erreur de type (dont `arabic-ui.test.cjs`, qui compare le balisage entre en et ar).

- [ ] **Step 5: Vérifier dans l'app**

Run: `npm run dev`. Ouvrir Réglages → Stockage, et vérifier :
- le total et les harness s'affichent ;
- un worktree créé à la main avec un fichier non suivi apparaît en « modifications non commitées » et demande confirmation ;
- la purge ne retire que les worktrees sans risque.

- [ ] **Step 6: Commit**

```bash
git add src/renderer/src/components/StorageSettings.tsx src/renderer/src/components/SettingsModal.tsx src/renderer/src/i18n/locales test/storage-settings-i18n.test.cjs
git commit -m "feat(stockage): onglet Stockage dans les Réglages"
```
