# Onglets d'étages — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ranger plusieurs étages (repos) en onglets dans une fenêtre hôte, avec barre d'onglets maison, pastille « ask me », détachement / déplacement sans rechargement, et disposition restaurée à la relance.

**Architecture:** Une fenêtre hôte (`BaseWindow`) contient une `WebContentsView` « barre d'onglets » (visible à ≥ 2 onglets) et une `WebContentsView` par étage. L'identité d'un étage reste son `webContents.id`, donc tout le câblage multi-hive existant (FloorRegistry, hive par étage, PTY owner, routage) est conservé ; seuls les morceaux « une page = une fenêtre » (titre, dialogues, focus, fermeture, `mainWindow`, `allWindows`) passent par un modèle d'onglets pur (`TabModel`) et un helper `hostWindowOf(wc)`.

**Tech Stack:** Electron 32.3.3 (`BaseWindow`, `WebContentsView`), electron-vite (entrées multiples), TypeScript, React (barre d'onglets), tests `node:test` en `.cjs` via `test/load-ts.cjs` + tests de câblage par regex sur les sources.

**Spec:** `docs/superpowers/specs/2026-12-01-onglets-etages-design.md`

## Global Constraints

- Node 22 via nvm pour `npm install`, `npm run dev`, les tests (`source ~/.nvm/nvm.sh && nvm use 22`). Tests : `npm run test:focused` ; types : `npm run typecheck`.
- **Aucun rechargement d'étage** lors d'un changement d'onglet, d'un détachement ou d'un déplacement : on déplace la `WebContentsView` (`removeChildView` / `addChildView`), jamais `loadURL`/`loadFile`/`reload` sur un étage existant.
- L'identité d'un étage = `webContents.id` de sa vue ; `FloorRegistry`, `HarnessRegistry`, `ptyManager.killByOwner(wc)`, `evt.sender` restent la clé. Pas de régression multi-hive.
- `webPreferences` d'un étage identiques à aujourd'hui (preload `../preload/index.js`, `sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`, `backgroundThrottling: false`, partition `persist:floor-${++floorSeq}` pour un étage non primaire, session par défaut pour le primaire).
- Fenêtre hôte : `titleBarStyle: 'hiddenInset'`, `backgroundColor: '#0a0a0a'`, `minWidth/minHeight` = `MIN_WIN`.
- Barre d'onglets : hauteur `TAB_BAR_HEIGHT = 36` px, présente **seulement si l'hôte a ≥ 2 onglets** ; à 1 onglet, l'étage occupe toute la fenêtre (identique à aujourd'hui). Marge gauche de la barre pour les feux macOS : `TAB_BAR_LEFT_INSET = 78` px.
- Libellé d'onglet : `basename(repoRoot)` ; sans repo : `New floor` (chaîne anglaise, la barre n'est pas traduite au MVP).
- Pastille : nombre de « ask me » en attente de l'étage, affichée sur **tous** les onglets dès que > 0.
- Onglets soumis au réglage `multiWindow` : désactivé = comportement actuel (pas de menu, ni ⌘T ni ⌘⇧N).
- Raccourcis via le menu d'application : « New Tab » `CmdOrCtrl+T`, « New Window » `CmdOrCtrl+Shift+N`, « Close Tab » `CmdOrCtrl+W` (ferme l'onglet actif de l'hôte focalisé ; si c'est son seul onglet, ferme l'hôte).
- Détacher par glisser : seulement si le pointeur est relâché **hors des bornes de la fenêtre hôte** ; sinon annulé.
- Fermer un onglet → dialogue natif actuel (`floorCloseWarning`). Fermer un hôte → **un** dialogue agrégé (`hostCloseWarning`). Fermer le dernier hôte / quitter → chemin actuel (`app:closeRequested`, `teardownAndQuit`, closing time) inchangé.
- Les nouvelles chaînes de `en.json` sont en anglais.
- Fin de chaque message de commit : `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Fermer un hôte qui contient le dernier étage d'un hive A **et** un étage d'un hive B dont un autre étage vit dans un autre hôte → le dialogue agrégé annonce l'arrêt de A seulement ; B continue. (test dans Task 3)
2. Fermer un hôte ferme **chaque** `webContents` d'étage qu'il contient (une `WebContentsView` n'est pas détruite avec sa fenêtre) → pas de terminaux ni de renderers orphelins. (test de câblage Task 6)
3. Détacher / déplacer un onglet ne recharge pas l'étage et garde son `webContents.id` : le chemin de déplacement n'appelle ni `loadURL`, ni `loadFile`, ni `reload`. (test de câblage Task 7)
4. ⌘W quand le focus est dans la barre d'onglets ferme l'onglet actif de l'hôte, jamais la vue barre. (test de câblage Task 6)
5. Fermer un onglet « New floor » (aucun repo choisi) ne crée aucun hive et ne modifie pas la disposition persistée. (test Task 2 + câblage Task 6)

---

### Task 1: Modèle d'onglets pur

**Files:**
- Create: `src/main/tabModel.ts`
- Test: `test/tab-model.test.cjs`

**Interfaces:**
- Produces:
  ```ts
  export type HostId = number; export type FloorId = number;
  export class TabModel {
    addHost(host: HostId): void;
    removeHost(host: HostId): FloorId[];            // floors qu'il contenait, dans l'ordre
    addTab(host: HostId, floor: FloorId, opts?: { activate?: boolean; index?: number }): void; // activate défaut true
    removeTab(floor: FloorId): { host: HostId; empty: boolean; active: FloorId | null } | null;
    move(floor: FloorId, to: HostId): { from: HostId; fromEmpty: boolean } | null; // devient actif dans `to`
    activate(floor: FloorId): HostId | null;
    hostOf(floor: FloorId): HostId | null;
    tabsOf(host: HostId): FloorId[];
    activeOf(host: HostId): FloorId | null;
    hosts(): HostId[];                               // ordre d'ajout
  }
  ```

- [ ] **Step 1: Write the failing tests** — `test/tab-model.test.cjs` charge le module via `require('./load-ts.cjs')` comme les autres tests. Cas :
  - `addTab` deux fois → `tabsOf(h)` = `[1, 2]`, `activeOf(h)` = `2` ; avec `{ activate: false }` l'actif ne change pas.
  - `removeTab(actif)` → le nouvel actif est le voisin de droite, sinon celui de gauche ; `removeTab` du dernier → `{ empty: true, active: null }`.
  - `move(2, h2)` → `tabsOf(h1)` = `[1]`, `tabsOf(h2)` contient `2`, `activeOf(h2)` = `2`, `hostOf(2)` = `h2`, retourne `{ from: h1, fromEmpty: false }`.
  - `move` vers le même hôte → `null`, rien ne change. `removeTab` / `activate` / `move` d'un étage inconnu → `null`.
  - `removeHost(h)` renvoie ses étages dans l'ordre et `hostOf` de chacun devient `null`.
- [ ] **Step 2: Run** `node --test test/tab-model.test.cjs` → FAIL (module absent).
- [ ] **Step 3: Implement `TabModel`** dans `src/main/tabModel.ts` (aucun import Electron).
- [ ] **Step 4: Run** `node --test test/tab-model.test.cjs` → PASS.
- [ ] **Step 5: Commit** `feat(tabs): modèle d'onglets pur`.

### Task 2: Disposition persistée et plan de restauration

**Files:**
- Create: `src/main/floorLayout.ts`
- Modify: `src/main/config.ts` (type `HarnessConfig` ~l.190, défauts ~l.342, nettoyage du patch ~l.573)
- Test: `test/floor-layout.test.cjs`

**Interfaces:**
- Produces:
  ```ts
  export interface FloorLayout { windows: { repos: string[]; active: number }[]; primary: { window: number; tab: number } | null }
  export function serializeLayout(hosts: { repos: (string | null)[]; activeIndex: number; hasPrimary: boolean; primaryIndex: number }[]): FloorLayout;
  export function planRestore(layout: unknown, openFloors: string[], exists: (p: string) => boolean): FloorLayout;
  ```
  - `serializeLayout` : retire les onglets sans repo (`null`), corrige `active` (index dans la liste filtrée, borné, 0 si l'actif était sans repo), omet les fenêtres vides, place la fenêtre du primaire **en premier** ; `primary` = position du primaire dans le résultat, `null` s'il n'a pas de repo.
  - `planRestore` : si `layout` est valide, l'utilise en filtrant les repos qui n'existent plus et les doublons (un repo n'apparaît qu'une fois, première occurrence gagne), en recalculant `active`/`primary` et en ajoutant à la fin, une fenêtre chacun, les repos de `openFloors` absents du layout ; sinon (absent / invalide) → une fenêtre par repo existant de `openFloors`, `primary` = `{ window: 0, tab: 0 }` s'il y en a au moins un. Résultat vide → `{ windows: [], primary: null }`.
- Config : nouvelle clé `floorLayout?: FloorLayout` (défaut absent) ; `updateConfig` la nettoie : repos absolus uniquement, `active`/`primary` entiers bornés, sinon la clé est ignorée. `openFloors` reste écrit comme aujourd'hui (liste plate, compat).

- [ ] **Step 1: Write the failing tests** (`test/floor-layout.test.cjs`, pur, `exists` injecté) :
  - `serializeLayout` : hôte `[A, null, B]` actif sur `null` → `{ repos: [A, B], active: 0 }` ; hôte vide omis ; hôte du primaire passé en premier avec `primary` correct ; primaire sans repo → `primary: null`.
  - `planRestore(undefined, [A, B], allExist)` → deux fenêtres `[[A],[B]]`, `primary {0,0}`.
  - `planRestore(layout [[A,B],[C]], [A,B,C], exists sans B)` → `[[A],[C]]`, `active` borné.
  - repo en double dans deux fenêtres → gardé dans la première seulement.
  - repo présent dans `openFloors` mais pas dans le layout → ajouté dans sa propre fenêtre à la fin.
  - layout invalide (`{ windows: 'x' }`) → repli sur `openFloors`.
  - Review Focus 5 : `serializeLayout` d'un hôte `[A, null]` (onglet « New floor » ouvert) donne le même résultat que `[A]`.
- [ ] **Step 2: Run** `node --test test/floor-layout.test.cjs` → FAIL.
- [ ] **Step 3: Implement** `serializeLayout` / `planRestore` et la clé `floorLayout` dans `config.ts`.
- [ ] **Step 4: Run** `node --test test/floor-layout.test.cjs` puis `npm run typecheck` → PASS / propre.
- [ ] **Step 5: Commit** `feat(tabs): disposition des onglets persistée et plan de restauration`.

### Task 3: Avertissement agrégé à la fermeture d'un hôte

**Files:**
- Modify: `src/main/floorClose.ts`
- Test: `test/floor-close.test.cjs` (existe ; ajouter des cas)

**Interfaces:**
- Consumes: `floorCloseWarning` existant (même forme de retour `{ message, detail } | null`, lire le fichier).
- Produces:
  ```ts
  export function hostCloseWarning(input: {
    floors: { owned: number; hiveKey: string | null }[];   // étages de l'hôte
    hiveFloorsElsewhere: (hiveKey: string) => number;      // étages de ce hive HORS de l'hôte
    hiveLive: (hiveKey: string) => number;                 // PTY vivants du hive
  }): { message: string; detail: string } | null;
  ```
  Retourne `null` si aucun terminal possédé et aucun hive qui s'arrête. Un hive s'arrête ssi `hiveFloorsElsewhere(key) === 0`. Le texte (anglais) mentionne le nombre d'onglets, de terminaux possédés, et de hives arrêtés avec leurs terminaux ; bouton géré par l'appelant (`Close window` / `Cancel`).

- [ ] **Step 1: Write the failing tests** :
  - Review Focus 1 : étages `[{owned:1, hiveKey:'a'}, {owned:0, hiveKey:'b'}]`, `elsewhere('a')=0`, `elsewhere('b')=1` → le texte compte 1 hive arrêté (A), pas B.
  - aucun terminal, tous les hives vivent ailleurs → `null`.
  - étages sans hive (`hiveKey: null`, onglets « New floor ») ignorés pour les hives.
  - deux étages du même hive dans l'hôte, aucun ailleurs → un seul hive compté.
- [ ] **Step 2: Run** `node --test test/floor-close.test.cjs` → FAIL.
- [ ] **Step 3: Implement** `hostCloseWarning`.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(tabs): avertissement agrégé à la fermeture d'une fenêtre`.

### Task 4: Page et preload de la barre d'onglets

**Files:**
- Create: `src/shared/tabs.ts`, `src/preload/tabs.ts`, `src/renderer/tabs.html`, `src/renderer/src/tabs/main.tsx`, `src/renderer/src/tabs/TabBar.tsx`, `src/renderer/src/tabs/tabs.css`
- Modify: `electron.vite.config.ts` (entrées `preload.input.tabs`, `renderer.input.tabs`)
- Test: `test/tab-bar.test.cjs`

**Interfaces:**
- Produces (`src/shared/tabs.ts`, pur) :
  ```ts
  export const TAB_BAR_HEIGHT = 36; export const TAB_BAR_LEFT_INSET = 78;
  export interface TabInfo { id: number; label: string; askCount: number; active: boolean }
  export interface TabBarState { tabs: TabInfo[] }
  export function tabLabel(repoRoot: string | null): string;      // basename, ou 'New floor'
  export function isOutside(p: { x: number; y: number }, b: { x: number; y: number; width: number; height: number }): boolean;
  ```
- Preload `tabs` expose `window.tabBar` :
  `onState(cb: (s: TabBarState) => void): () => void` (canal `tabs:state`), `activate(id)`, `close(id)`, `newTab()`, `contextMenu(id)` (`ipcRenderer.send` sur `tabs:activate` / `tabs:close` / `tabs:new` / `tabs:contextMenu`), `dragEnd(id: number, screenX: number, screenY: number)` (`tabs:dragEnd`).
- La page : barre horizontale `height: 36px`, `padding-left: 78px`, fond `#0a0a0a`, `-webkit-app-region: drag` sur la barre, `no-drag` sur les onglets et boutons ; onglet = libellé + pastille ronde si `askCount > 0` + croix ; bouton `+` → `newTab()` ; clic → `activate` ; clic milieu ou croix → `close` ; clic droit → `contextMenu` ; glisser : `pointerdown` + `setPointerCapture`, au `pointerup` après un déplacement > 8 px → `dragEnd(id, e.screenX, e.screenY)` (le main décide via `isOutside`).

- [ ] **Step 1: Write the failing tests** (`test/tab-bar.test.cjs`) :
  - `tabLabel('/a/b/ereboard')` = `'ereboard'`, `tabLabel(null)` = `'New floor'`.
  - `isOutside` : point dans les bornes → `false` ; sur le bord droit exclu (`x === b.x + b.width`) → `true` ; au-dessus → `true`.
  - câblage : `electron.vite.config.ts` contient `tabs: resolve(__dirname, 'src/preload/tabs.ts')` et `tabs: resolve(__dirname, 'src/renderer/tabs.html')` ; `src/preload/tabs.ts` utilise `contextBridge.exposeInMainWorld('tabBar'` et les 6 canaux ci-dessus.
- [ ] **Step 2: Run** `node --test test/tab-bar.test.cjs` → FAIL.
- [ ] **Step 3: Implement** les fichiers ; `npm run build` doit produire `out/preload/tabs.js` et `out/renderer/tabs.html`.
- [ ] **Step 4: Run** le test, `npm run typecheck`, `npm run build` → PASS / propre / les deux fichiers existent.
- [ ] **Step 5: Commit** `feat(tabs): page et preload de la barre d'onglets`.

### Task 5: Fenêtres hôtes et étages en vues (parité, un onglet par fenêtre)

But : remplacer « un étage = une `BrowserWindow` » par « un étage = une `WebContentsView` dans une `HostWindow` », **sans encore offrir plusieurs onglets** : chaque création d'étage crée son hôte. Le comportement visible doit être identique à aujourd'hui.

**Files:**
- Create: `src/main/hostWindow.ts`
- Modify: `src/main/index.ts` (`createWindow` ~l.1772-1985, `mainWindow`/`allWindows` ~l.540-545, `liveWebContents` ~l.1600, `floorCascade` ~l.1650, hire/second-instance ~l.1676-1730, `focusOwner` ~l.3293, sites `BrowserWindow.fromWebContents` l.2166/2719/3590/3944/3967 et `floor:release` ~l.3698, `onConfigWritten` ~l.5295, `before-quit` ~l.5281, `activate` ~l.5275, `attachBoundFloors` ~l.383)
- Test: `test/host-window-wiring.test.cjs`

**Interfaces:**
- Consumes: `TabModel` (Task 1), `TAB_BAR_HEIGHT`, `TAB_BAR_LEFT_INSET`, `TabBarState` (Task 4).
- Produces (`src/main/hostWindow.ts`) :
  ```ts
  export class HostWindow {
    readonly win: Electron.BaseWindow; readonly id: number;   // id = win.id
    constructor(opts: { bounds?: Partial<Electron.Rectangle>; tabBarPreload: string; tabBarUrl: { url?: string; file?: string } });
    attach(view: Electron.WebContentsView): void;   // addChildView + layout
    detach(view: Electron.WebContentsView): void;   // removeChildView, ne détruit pas la vue
    show(view: Electron.WebContentsView): void;     // seule vue d'étage visible ; focus son webContents
    setTabs(state: TabBarState): void;              // barre visible ssi state.tabs.length >= 2, relayout, envoie 'tabs:state'
    readonly barContents: Electron.WebContents;
  }
  ```
  Relayout sur `resize` : barre `{ x:0, y:0, width, height: 36 }` si visible ; étages `{ x:0, y: barVisible ? 36 : 0, width, height - y }`.
- Dans `index.ts` :
  - `const tabs = new TabModel(); const hosts = new Map<number, HostWindow>(); const floorViews = new Map<number, Electron.WebContentsView>();` (clé = `webContents.id`) — remplacent `allWindows`.
  - `function hostWindowOf(wc: Electron.WebContents): Electron.BaseWindow | null` — remplace tous les `BrowserWindow.fromWebContents(...)`.
  - `let activeFloor: Electron.WebContents | null` remplace `mainWindow` : l'étage actif de l'hôte le plus récemment focalisé (mis à jour sur `focus` de l'hôte et sur activation d'onglet). `primaryFloor: Electron.WebContents | null` = l'étage à session par défaut, sink PTY par défaut (`ptyManager.attachWebContents`), réassigné à un autre étage vivant s'il se ferme (comme aujourd'hui).
  - `function createFloor(opts: { floor?: boolean; repoRoot?: string; host?: number | 'new' }): Electron.WebContents` remplace `createWindow` : crée la `WebContentsView` avec les `webPreferences` actuelles, garde tout le câblage par étage existant (bind repo + attache hive avant chargement, titre via `page-title-updated` du webContents, permissions de session, `setWindowOpenHandler`, `did-start-navigation`, chargement de l'URL renderer), l'ajoute à l'hôte (`'new'` défaut : nouvel hôte en cascade, ou bornes `window.bounds` s'il porte le primaire).
  - Fermeture : la logique actuelle de `win.on('close')` / `win.on('closed')` est découpée en `confirmFloorClose(wc): boolean` (dialogue `floorCloseWarning` sur `hostWindowOf(wc)`) et `onFloorClosed(wc)` (tout le corps actuel de `'closed'` : unbind, persist, killByOwner, detach hive, réassignation primaire, `syncKeepAwake`). À cette tâche, l'hôte n'a qu'un étage : `close` de l'hôte = chemin actuel (étage → `confirmFloorClose`, dernier hôte → `app:closeRequested` à `activeFloor`) ; `closed` de l'hôte → `onFloorClosed` + `wc.close()` pour son étage.
  - Le titre d'un hôte = titre de son étage actif (`floorTitle(repo)` ou `Ereboard`).
  - `app.on('activate')` : `BaseWindow.getAllWindows().length === 0` → `createFloor({})`.
  - Géométrie `window.bounds` : sauvegardée pour l'hôte qui contient `primaryFloor` (mêmes règles : pas minimisé/maximisé, debounce 400 ms).

- [ ] **Step 1: Write the failing wiring tests** (`test/host-window-wiring.test.cjs`, regex sur `src/main/index.ts` et `src/main/hostWindow.ts`, même style que `test/hive-runtime-wiring.test.cjs`) :
  - `index.ts` ne contient plus `new BrowserWindow(`, ni `BrowserWindow.fromWebContents(`, ni `allWindows`, ni `mainWindow`.
  - `createFloor` crée `new WebContentsView(` avec `backgroundThrottling: false`, `sandbox: true` et `partition: \`persist:floor-${++floorSeq}\``.
  - `hostWindow.ts` utilise `new BaseWindow(` avec `titleBarStyle: 'hiddenInset'` et `addChildView(` / `removeChildView(`.
  - le gestionnaire `closed` de l'hôte appelle `onFloorClosed(` puis `.close()` sur le webContents de chaque étage (Review Focus 2).
- [ ] **Step 2: Run** `node --test test/host-window-wiring.test.cjs` → FAIL.
- [ ] **Step 3: Implement** `HostWindow` et la bascule de `index.ts`. Adapter les tests de câblage existants qui citent `allWindows` / `mainWindow` / `createWindow` (garder leur intention, changer les noms).
- [ ] **Step 4: Run** `npm run typecheck` et `npm run test:focused` → propre, 0 échec.
- [ ] **Step 5: Commit** `refactor(tabs): étages en WebContentsView dans des fenêtres hôtes`.

### Task 6: Plusieurs onglets — ouvrir, activer, fermer

**Files:**
- Modify: `src/main/index.ts` (`installAppMenu` ~l.1995, `window:newFloor` ~l.4070, création/fermeture d'étage, nouveaux IPC `tabs:*`)
- Modify: `src/preload/index.ts` (ajouter `newTab()` à côté de `newFloor`, canal `window:newTab`)
- Test: `test/host-window-wiring.test.cjs` (ajouter), `test/floor-open-hive.test.cjs` si des noms changent

**Interfaces:**
- Consumes: `TabModel`, `HostWindow.setTabs/show`, `tabLabel`, `hostCloseWarning` (Task 3), `confirmFloorClose`/`onFloorClosed` (Task 5).
- Produces dans `index.ts` :
  - `function openTab(): Electron.WebContents | null` — si `multiWindow` off → `null` ; sinon `createFloor({ floor: true, host: <hôte focalisé> ?? 'new' })`. `openFloor()` (⌘⇧N) reste « nouvel hôte ».
  - `function closeTab(floorId: number): void` — `confirmFloorClose` ; si confirmé : `tabs.removeTab`, `host.detach(view)`, `onFloorClosed(wc)`, `wc.close()` ; hôte vide → `host.win.close()` sans nouveau dialogue (drapeau interne pour sauter la confirmation d'hôte).
  - `function pushTabs(hostId: number): void` — construit `TabBarState` (libellés `tabLabel(floors.repoOf(id))`, `askCount` de `askCounts.get(id) ?? 0`, actif) et appelle `host.setTabs` ; appelé après tout changement (ajout, retrait, activation, bind de repo, compteur).
  - IPC `tabs:activate` / `tabs:close` / `tabs:new` reçus de `host.barContents` : l'hôte est résolu par l'émetteur (barre), jamais par un id fourni seul ; un `floorId` qui n'appartient pas à cet hôte est ignoré.
  - Menu : « New Tab » `CmdOrCtrl+T` → `openTab()`, « New Window » `CmdOrCtrl+Shift+N` → `openFloor()`, « Close Tab » `CmdOrCtrl+W` → `closeTab(activeOf(hôte focalisé))` ou ferme l'hôte s'il n'a qu'un onglet ; remplace `{ role: 'close' }`.
  - Fermeture d'un hôte à plusieurs étages (bouton rouge) : si c'est le dernier hôte → chemin app actuel ; sinon `hostCloseWarning` (bouton `Close window` / `Cancel`) puis, au `closed`, `onFloorClosed` + `wc.close()` pour chaque étage de `tabs.removeHost(id)`.

- [ ] **Step 1: Write the failing wiring tests** :
  - `installAppMenu` contient `accelerator: 'CmdOrCtrl+T'`, `'CmdOrCtrl+Shift+N'`, `'CmdOrCtrl+W'` et n'a plus `role: 'close'`.
  - le handler de « Close Tab » passe par `closeTab(` et non par `webContents.getFocusedWebContents()` (Review Focus 4 : le focus dans la barre ne doit pas viser la barre).
  - les handlers `tabs:*` résolvent l'hôte via l'émetteur (`evt.sender`) comparé à `barContents`.
  - `closeTab` n'appelle pas `harnesses.attach` et un étage sans repo ne déclenche pas `persistOpenFloors` (Review Focus 5 côté câblage : `onFloorClosed` garde la condition `hadRepo`).
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npm run typecheck` et `npm run test:focused` → propre, 0 échec.
- [ ] **Step 5: Commit** `feat(tabs): plusieurs étages en onglets dans une fenêtre`.

### Task 7: Détacher et déplacer un onglet

**Files:**
- Modify: `src/main/index.ts`
- Test: `test/host-window-wiring.test.cjs` (ajouter)

**Interfaces:**
- Consumes: `TabModel.move`, `HostWindow.attach/detach/show`, `isOutside` (Task 4), `pushTabs`.
- Produces :
  - `function moveFloor(floorId: number, to: number | 'new', at?: { x: number; y: number }): void` — `'new'` crée un hôte (positionné à `at` s'il est fourni, sinon en cascade) ; `fromHost.detach(view)`, `toHost.attach(view)`, `toHost.show(view)`, `tabs.move`, `pushTabs` des deux hôtes, titre mis à jour, hôte source vide → fermé sans dialogue. **Aucun** `loadURL` / `loadFile` / `reload`.
  - IPC `tabs:contextMenu` → `Menu.buildFromTemplate([...]).popup({ window: host.win })` avec : « Detach to New Window » → `moveFloor(id, 'new')` ; « Move to Window » sous-menu listant les autres hôtes (libellé = titre de l'hôte) → `moveFloor(id, hostId)` ; « Close Tab » → `closeTab(id)`. « Detach » est absent si l'hôte n'a qu'un onglet.
  - IPC `tabs:dragEnd` (`id, screenX, screenY`) → si `isOutside({x:screenX,y:screenY}, host.win.getBounds())` et l'hôte a ≥ 2 onglets → `moveFloor(id, 'new', { x: screenX, y: screenY })` ; sinon rien.

- [ ] **Step 1: Write the failing wiring tests** :
  - Review Focus 3 : le corps de `moveFloor` ne contient ni `loadURL`, ni `loadFile`, ni `reload` ; il contient `.detach(` et `.attach(`.
  - le handler `tabs:dragEnd` appelle `isOutside(`.
  - le menu contextuel contient `'Detach to New Window'` et `'Move to Window'`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npm run typecheck` et `npm run test:focused` → propre, 0 échec.
- [ ] **Step 5: Commit** `feat(tabs): détacher et déplacer un onglet sans rechargement`.

### Task 8: Pastille « ask me »

**Files:**
- Modify: `src/renderer/src/App.tsx` (composant toujours monté), `src/preload/index.ts`, `src/main/index.ts`
- Test: `test/host-window-wiring.test.cjs` (ajouter)

**Interfaces:**
- Consumes: `useOpenQuestionCount(enabled: boolean): number` (`src/renderer/src/components/ConversationView.tsx:863`), `pushTabs`.
- Produces : preload `reportAskCount(n: number): void` (`ipcRenderer.send('floor:askCount', n)`) ; dans `App.tsx`, un étage avec repo appelle `useOpenQuestionCount(true)` une fois et envoie la valeur à chaque changement ; main : `const askCounts = new Map<number, number>()` keyed by `evt.sender.id`, entier ≥ 0 borné (sinon ignoré), `pushTabs(hôte de l'émetteur)` si la valeur change ; entrée supprimée dans `onFloorClosed`.

- [ ] **Step 1: Write the failing wiring tests** : `App.tsx` appelle `useOpenQuestionCount(` et `reportAskCount(` ; le handler `floor:askCount` écrit dans `askCounts` avec `evt.sender.id` et appelle `pushTabs(` ; `onFloorClosed` fait `askCounts.delete(`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npm run typecheck` et `npm run test:focused` → propre, 0 échec.
- [ ] **Step 5: Commit** `feat(tabs): pastille des ask me en attente sur les onglets`.

### Task 9: Restaurer la disposition à la relance

**Files:**
- Modify: `src/main/index.ts` (`persistOpenFloors` ~l.3285, démarrage ~l.5260-5272)
- Test: `test/host-window-wiring.test.cjs` (ajouter)

**Interfaces:**
- Consumes: `serializeLayout`, `planRestore` (Task 2), `TabModel`, `createFloor`.
- Produces :
  - `persistOpenFloors()` écrit `openFloors` (liste plate, comme aujourd'hui) **et** `floorLayout = serializeLayout(...)` construit depuis `tabs.hosts()` / `tabsOf` / `activeOf` / `primaryFloor` ; appelé aussi après `moveFloor`, activation d'onglet et `closeTab` (mêmes conditions qu'aujourd'hui : pas pendant un quit).
  - Démarrage : `const plan = planRestore(cfg.floorLayout, cfg.openFloors ?? [], existsSync)` ; aucun étage → `createFloor({})` ; sinon pour chaque fenêtre du plan, dans l'ordre, un hôte ; ses onglets créés dans l'ordre ; l'étage `plan.primary` créé **sans** `floor: true` (session par défaut), tous les autres avec `floor: true` ; puis `show` de l'onglet `active` de chaque hôte.

- [ ] **Step 1: Write the failing wiring tests** : le démarrage appelle `planRestore(` ; `persistOpenFloors` appelle `serializeLayout(` et écrit `floorLayout` ; `moveFloor` et `closeTab` appellent `persistOpenFloors(`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npm run typecheck` et `npm run test:focused` → propre, 0 échec.
- [ ] **Step 5: Commit** `feat(tabs): onglets restaurés groupés à la relance`.

### Task 10: Vérification manuelle dans Electron

**Files:** aucun.

- [ ] **Step 1:** `source ~/.nvm/nvm.sh && nvm use 22 && npm run dev`. Liste à faire passer par l'utilisateur (l'agent ne peut pas faire de capture d'écran) :
  1. Une fenêtre, un étage : identique à avant (pas de barre, en-tête à sa place).
  2. ⌘T : la barre apparaît, nouvel onglet « New floor » avec le choix du repo ; choisir un repo → libellé mis à jour. Fermer un onglet « New floor » : rien d'autre ne bouge.
  3. Changer d'onglet : aucun rechargement (un terminal qui défile continue), le titre de la fenêtre suit.
  4. Clic droit → « Detach to New Window », puis « Move to Window » : l'étage garde son état. Glisser un onglet hors de la fenêtre : nouvelle fenêtre au point de relâchement ; relâcher dans la fenêtre : rien.
  5. Une question « ask me » en attente → pastille sur l'onglet.
  6. ⌘W ferme l'onglet actif, y compris après un clic dans la barre ; le dernier onglet ferme la fenêtre.
  7. Fermer une fenêtre de 2 onglets avec terminaux : un seul dialogue ; les hives encore présents ailleurs continuent.
  8. Quitter puis relancer : mêmes fenêtres, mêmes onglets, même onglet actif.
- [ ] **Step 2:** Consigner les écarts constatés dans le résumé final.
