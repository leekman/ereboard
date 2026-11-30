# Hives en parallèle — plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal :** faire tourner plusieurs hives en même temps dans un seul process Electron, chaque étage
rattaché au sien, sans relance de l'app ; supprimer au préalable Slack, webhooks et plafonds de dépense.

**Architecture :** un `HarnessRuntime` regroupe tout ce qui est par hive (HiveManager, HookServer,
MemoryManager, MemoryReflector, ControlRegistry, CircuitBreaker, WorkerWakeWatchdog, CostLedgerTotals,
timers et bookkeeping workers), construit pour un `home` fixe et qui émet uniquement vers les étages de
son hive. Un `HarnessRegistry` générique et pur associe étages ↔ home ↔ runtime (démarré au premier
étage, arrêté au dernier). `index.ts` résout le runtime par l'émetteur IPC, par le PTY ou en itérant
sur les runtimes actifs — plus jamais via `readConfig().harnessHome`.

**Tech Stack :** Electron, TypeScript, React + zustand, tests `node:test` en `.cjs` via `test/load-ts.cjs`
(modules purs) et tests de câblage par lecture de source (style `test/floor-ipc-wiring.test.cjs`).

**Spec :** `docs/superpowers/specs/2026-11-30-hives-paralleles-design.md`

## Global Constraints

- Node 22 (nvm) pour `npm`, tests et dev ; jamais Node 26 avec Electron.
- Tests : `node --test test/<fichier>.test.cjs` ; à la fin de chaque tâche, `npm run typecheck` et
  `npm run test:focused` passent (sauf les 2 échecs déjà présents sur main : model-catalog-remote,
  model picker — ne pas les « corriger »).
- Aucune nouvelle dépendance.
- Aucune perte de données : hives sur disque, `config.repoHarnesses`, `config.harnessHome`, SQLite
  `harness.db` restent lisibles ; une config contenant des clés supprimées (Slack, webhooks, plafonds)
  se charge sans erreur (clés ignorées puis retirées à la prochaine écriture).
- Entrée renderer = non fiable : le hive d'une requête vient **toujours** de `evt.sender.id`
  (étage → home), jamais d'un chemin envoyé par le renderer.
- Un événement d'un hive n'atteint **jamais** un étage d'un autre hive.
- Textes UI en français, ton de l'app ; nouvelles clés i18n dans `en.json` (+ `zh-CN`, `ar` si le
  fichier a déjà la section).
- Le dev tourne peut-être pendant le travail : ne jamais lancer `npm run build` ni `electron-builder`
  dans ce dossier.

## Review Focus

1. **Deux hives avec un agent du même id** (les deux ont `god`, ou deux `alice`) : terminaux, contrôle
   (pause/steer/halt), coupe-circuit, télémétrie et historique de commandes restent séparés. → tests
   Tâche 4 (ids PTY) et Tâche 8 (clés qualifiées).
2. **Fermeture du dernier étage d'un hive pendant qu'un worker éphémère ou une mémoire minait** : le
   runtime s'arrête proprement, aucun timer ne survit, l'autre hive continue. → test Tâche 3
   (`stop()` libère tout) et Tâche 2 (detach du dernier étage seulement).
3. **Un étage pas encore lié à un repo** (fenêtre neuve) qui appelle des IPC `hive:*` : réponse vide,
   pas d'exception, pas d'accès au hive d'un autre étage. → test Tâche 5.
4. **Redémarrage de l'app avec plusieurs étages de hives différents ouverts** : chacun revient dans
   son hive, chacun avec son orchestrateur. → test Tâche 9 (`persistOpenFloors` / restauration).
5. **Ouverture d'un repo non lié alors qu'aucun autre hive n'est actif** : pas de modale inutile,
   comportement actuel de `resolveRepoHarness`. → test Tâche 9.

---

## Carte des fichiers

| Fichier | Rôle |
|---|---|
| `src/main/harnessKey.ts` (nouveau) | `harnessKey(home)` : clé courte stable d'un hive |
| `src/shared/ptyIds.ts` (nouveau) | `ptyIdFor(key, agentId)`, `godPtyIdFor(key)` — partagé main/renderer |
| `src/main/harnessRegistry.ts` (nouveau) | registre pur étages ↔ home ↔ runtime |
| `src/main/harnessRuntime.ts` (nouveau) | services par hive, `start()`/`stop()`, `emit` vers ses étages |
| `src/main/agentKeys.ts` (nouveau) | qualification `key:agentId` + migrations des réglages/SQLite |
| `src/main/index.ts` | suppression des singletons par hive, résolution du runtime |
| `src/main/hooks.ts` | `getWebContents` → `emit` |
| `src/main/ptyRouting.ts` | PTY partagé limité aux étages de son hive |
| `src/main/db.ts` | colonne `harness` sur `command_history` |
| `src/renderer/src/hooks/useHive.ts`, `store/respawn.ts`, `components/AddAgentModal.tsx` | ids PTY qualifiés, home de l'étage |
| `src/renderer/src/components/FloorRepoPicker.tsx` | choix « son propre hive / rejoindre » |
| `src/preload/index.ts` | IPC ajoutés/retirés |

---

### Tâche 0a : Supprimer Slack

**Files :**
- Delete : `src/main/slack.ts`, `src/main/slack-trigger.cjs`, `resources/md-slack-reply.cjs`, `test/slack.test.cjs`
- Modify : `src/main/index.ts` (bloc ~1415–1800 + handlers `slack:*` ~4512–4583, `informGod` param `slack`,
  `MD_SLACK_REPLY_CONFIG`, `startSlackServer`/`stopSlackServer` dans boot, `changeHarnessHome` et quit),
  `src/main/config.ts` (clés Slack), `src/preload/index.ts`, `electron-builder.yml` (entrée
  `extraResources` md-slack-reply), `tools/copy-main-assets.cjs`, `resources/skills/capabilities/SKILL.md`,
  composants renderer qui affichent Slack (`SettingsModal`, `CommandCenterPanel`, `TriggersTab`,
  `TasksKanban`, `MessageQueueComposer`, `WorkersTab`, `App.tsx`, `store/*`), `src/shared/taskLedger.ts`,
  `src/main/{integrationBroker,knowledge,hire,hiddenClaude,telemetry,hive}.ts` pour toute mention fonctionnelle, i18n.
- Test : `test/no-slack-webhook.test.cjs` (nouveau)

- [ ] **Step 1 : test de non-régression par source**

`test/no-slack-webhook.test.cjs`, test `'slack is gone from main, preload and build'` : lit
`src/main/index.ts`, `src/preload/index.ts`, `electron-builder.yml`, `tools/copy-main-assets.cjs` et
asserte `doesNotMatch(/slack/i)` ; asserte `!fs.existsSync('src/main/slack.ts')`,
`!fs.existsSync('src/main/slack-trigger.cjs')`, `!fs.existsSync('resources/md-slack-reply.cjs')`.
Test `'a config carrying legacy slack keys still loads'` : écrit un `config.json` (userData mocké comme
dans `test/floors.test.cjs`) contenant les clés Slack actuelles de `HarnessConfig`, appelle `readConfig()`,
asserte qu'il ne jette pas et que `harnessHome` est conservé.

- [ ] **Step 2 : lancer, constater l'échec** — `node --test test/no-slack-webhook.test.cjs` → FAIL.
- [ ] **Step 3 : supprimer** fichiers, code, IPC, UI, i18n, clés de config. `grep -rni slack src resources tools electron-builder.yml`
  ne doit plus rien renvoyer de fonctionnel (seuls commentaires historiques tolérés hors des fichiers testés).
- [ ] **Step 4 : vérifier** — test vert, `npm run typecheck`, `npm run test:focused`.
- [ ] **Step 5 : commit** `chore: supprimer l'intégration Slack`.

### Tâche 0b : Supprimer les webhooks et l'historique des triggers

**Files :**
- Delete : `src/main/webhook.ts`, `src/main/triggerHistory.ts` (n'enregistre que des événements webhook),
  `test/webhook-endpoints.test.cjs`, `src/renderer/src/components/triggers/WebhooksSection.tsx`,
  `src/renderer/src/components/triggers/TriggerHistoryTab.tsx` (+ `JsonEditor.tsx` s'il n'a plus d'usage)
- Modify : `src/main/index.ts` (bloc ~1810–2190, handlers `webhooks:*`/`webhook:*` ~4617–4860,
  `reconcileWebhookServer`, kv `triggers.webhook.*`), `src/main/config.ts` (`webhookTriggers` & co),
  `src/shared/triggers.ts` (types webhook), `src/preload/index.ts`, `TriggersTab.tsx`, `triggers/api.ts`,
  `triggers/ui.tsx`, `store/store.ts`, i18n, `test/settings-one-save.test.cjs` si besoin.
- Test : étendre `test/no-slack-webhook.test.cjs`

- [ ] **Step 1 :** ajouter `'webhooks and trigger history are gone'` : mêmes fichiers lus, `doesNotMatch(/webhook/i)`
  sur `index.ts` et `preload/index.ts` ; fichiers supprimés absents ; config avec `webhookTriggers` se charge.
- [ ] **Step 2 :** FAIL.
- [ ] **Step 3 :** supprimer. Le panneau Triggers garde les triggers de contexte (compact/clear) et les missions.
- [ ] **Step 4 :** test vert + typecheck + test:focused.
- [ ] **Step 5 :** commit `chore: supprimer les webhooks et l'historique des triggers`.

### Tâche 0c : Supprimer les plafonds de dépense

**Files :**
- Modify : `src/main/config.ts` (`costCapUsd`, `costCapTokens`, `agentTokenCaps`, helper ~687–712),
  `src/main/breaker.ts` (déclencheurs coût $ et tokens), `src/main/index.ts` (`config:setAgentTokenCap`,
  usages dans `runBreakerBeat`/workers), `src/shared/hire.ts`, `src/preload/index.ts`,
  `SettingsModal.tsx`, `AddAgentModal.tsx`, `CommandCenterPanel.tsx`, `store/config.ts`, i18n.
- Delete : `test/agent-token-cap.test.cjs`
- Test : `test/breaker.test.cjs` (adapter), `test/no-slack-webhook.test.cjs` (étendre)

- [ ] **Step 1 :** dans `breaker.test.cjs`, retirer les cas cap $ / cap tokens et ajouter
  `'breaker never trips on cost alone'` : un échantillon d'usage énorme avec `progressing: true` et sans
  appels répétés reste `healthy` sur 5 beats. Garder intacts les cas comportementaux (appels identiques
  répétés, tempête d'erreurs, absence de progrès). Étendre le test de source : `doesNotMatch(/costCapUsd|costCapTokens|agentTokenCap/)`
  sur `config.ts`, `index.ts`, `preload/index.ts`, `breaker.ts`.
- [ ] **Step 2 :** FAIL.
- [ ] **Step 3 :** supprimer. `maxConcurrentWorkers` et l'affichage des coûts (`costLifetime.ts`, ledger) restent.
- [ ] **Step 4 :** tests verts + typecheck + test:focused.
- [ ] **Step 5 :** commit `chore: supprimer les plafonds de dépense`.

### Tâche 1 : Clé de hive et ids PTY qualifiés

**Files :**
- Create : `src/main/harnessKey.ts`, `src/shared/ptyIds.ts`
- Test : `test/harness-key.test.cjs`

**Interfaces :**
- Produces : `harnessKey(home: string): string` — 8 premiers hex du sha1 du chemin résolu
  (`resolve(expandTilde(home))`, `realpathSync.native` si le dossier existe). Stable entre appels.
- Produces : `ptyIdFor(key: string, agentId: string): string` → `` `pty-${key}-${agentId}` `` ;
  `godPtyIdFor(key: string): string` → `ptyIdFor(key, GOD_ID)` ; `isGodPtyId(id: string): boolean`
  (vrai pour `pty-god` historique et pour tout `pty-<8hex>-god`).

- [ ] **Step 1 :** tests : même home avec/sans `~`, avec slash final → même clé ; deux homes → clés
  différentes ; clé = `/^[0-9a-f]{8}$/` ; `ptyIdFor('abcd1234','alice') === 'pty-abcd1234-alice'` ;
  `isGodPtyId('pty-god')`, `isGodPtyId('pty-abcd1234-god')` vrais, `isGodPtyId('pty-abcd1234-alice')` faux.
- [ ] **Step 2 :** FAIL. **Step 3 :** implémenter. **Step 4 :** PASS.
- [ ] **Step 5 :** commit `feat(hive): clé de hive et ids PTY qualifiés`.

### Tâche 2 : `HarnessRegistry`

**Files :**
- Create : `src/main/harnessRegistry.ts`
- Test : `test/harness-registry.test.cjs`

**Interfaces :**
- Produces :
  ```ts
  export interface RuntimeLike { readonly home: string; start(): Promise<void>; stop(): Promise<void>; }
  export class HarnessRegistry<R extends RuntimeLike> {
    constructor(factory: (home: string) => R);
    attach(floorId: number, home: string): Promise<R>;   // démarre si 1er étage ; ré-attacher ailleurs détache d'abord
    detach(floorId: number): Promise<void>;              // arrête le runtime si c'était son dernier étage
    runtimeFor(floorId: number): R | null;
    byHome(home: string): R | null;
    floorsOf(home: string): number[];
    all(): R[];
    stopAll(): Promise<void>;
  }
  ```
  Les homes sont comparés résolus (`resolve(expandTilde())`).

- [ ] **Step 1 :** tests avec un faux runtime qui compte `start`/`stop` :
  - deux étages sur le même home → 1 `start`, `floorsOf` = 2 ids ;
  - deux homes → 2 runtimes distincts, `all().length === 2` ;
  - detach d'un des deux étages d'un home → pas de `stop` ; detach du dernier → 1 `stop`, `byHome` null ;
  - detach d'un étage du hive A ne touche pas le hive B ;
  - ré-attacher un étage de A vers B → A arrêté s'il était seul, B démarré ;
  - deux `attach` concurrents sur le même home (sans await entre) → 1 seul `start` ;
  - `runtimeFor(inconnu)` → null ; `stopAll` arrête tout.
- [ ] **Step 2 :** FAIL. **Step 3 :** implémenter (garder la promesse de démarrage en cours par home).
- [ ] **Step 4 :** PASS. **Step 5 :** commit `feat(hive): registre des hives actifs`.

### Tâche 3 : `HarnessRuntime`

**Files :**
- Create : `src/main/harnessRuntime.ts`
- Modify : `src/main/hooks.ts` (param `getWebContents: () => WebContents | null` → `emit: (channel: string, payload: unknown) => void` ; les 3 envois ~412/613/630 passent par `emit`)
- Test : `test/harness-runtime.test.cjs`, adapter les tests existants de `HookServer`

**Interfaces :**
- Consumes : `harnessKey` (T1), `RuntimeLike` (T2).
- Produces :
  ```ts
  export interface RuntimeDeps {
    sinks: () => Electron.WebContents[];          // étages de CE hive (fourni par index.ts via le registre)
    getConfig: () => HarnessConfig;
    otlpUrl: () => string | null;
  }
  export class HarnessRuntime implements RuntimeLike {
    readonly home: string; readonly key: string;
    readonly hive: HiveManager; readonly hookServer: HookServer; readonly memory: MemoryManager;
    readonly reflector: MemoryReflector; readonly control: ControlRegistry; readonly breaker: CircuitBreaker;
    readonly workerWake: WorkerWakeWatchdog; readonly costTotals: CostLedgerTotals;
    readonly ptyToAgent: Map<string, string>;
    readonly worktreePaths: Map<string, string>; readonly worktreeOrigins: Map<string, string>;
    readonly worktreeSubdirs: Map<string, string>; readonly liveWorkers: Map<string, WorkerRec>;
    readonly preservedWorktrees: Map<string, PreservedWorktree>;
    constructor(home: string, deps: RuntimeDeps);
    emit(channel: string, payload: unknown): boolean;  // vers deps.sinks() uniquement ; false si aucun
    addTimer(t: NodeJS.Timeout): void;                 // tout timer par hive passe par là
    onStop(fn: () => void | Promise<void>): void;      // nettoyages enregistrés par index.ts
    start(): Promise<void>;  // bootstrap hive, router, hookServer, memory, reflector
    stop(): Promise<void>;   // inverse + timers + onStop + stopAllProxyBridges ; idempotent
  }
  ```
  Chaque service est construit avec `() => this.home` (plus `readConfig().harnessHome`). `WorkerRec` et
  `PreservedWorktree` sont déplacés de `index.ts` vers ce module (ou un `workerTypes.ts`).

- [ ] **Step 1 :** tests (electron mocké comme `test/floors.test.cjs`, homes dans `os.tmpdir()`) :
  - `start()` crée `<home>/hive/registry.json` et le socket `<home>/hive/hooks.sock` ;
  - deux runtimes sur deux homes démarrent ensemble, sockets distincts, `key` distinctes ;
  - `emit` n'appelle `send` que sur les sinks du runtime (deux faux WebContents par runtime) ;
  - `stop()` : socket retiré, aucun timer actif (`addTimer` d'un `setInterval` puis `stop` → le callback
    ne se déclenche plus après 50 ms), callbacks `onStop` appelés une fois, second `stop()` sans effet.
- [ ] **Step 2 :** FAIL. **Step 3 :** implémenter ; adapter `HookServer` et ses tests.
- [ ] **Step 4 :** PASS + typecheck. **Step 5 :** commit `feat(hive): runtime par hive`.

### Tâche 4 : Câbler les runtimes dans `index.ts` (services, timers, PTY)

C'est la tâche la plus lourde ; elle remplace les singletons par hive sans encore changer l'ouverture
des repos (un seul hive actif en pratique à ce stade, celui de `config.harnessHome`).

**Files :**
- Modify : `src/main/index.ts`, `src/main/ptyRouting.ts`, `src/main/pty.ts` (si besoin pour `killAll`)
- Test : `test/hive-runtime-wiring.test.cjs` (nouveau), `test/pty-routing.test.cjs`

**Interfaces :**
- Consumes : T1–T3.
- Produces (dans `index.ts`, utilisés par T5–T9) :
  - `const harnesses = new HarnessRegistry<HarnessRuntime>(home => new HarnessRuntime(home, {...}))`
    avec `sinks` = `harnesses.floorsOf(home)` → `webContents.fromId`.
  - `runtimeForSender(wc: Electron.WebContents): HarnessRuntime | null`
  - `runtimeForPty(ptyId: string): HarnessRuntime | null` (via `ptyHive: Map<string, string>` ptyId → home, rempli au spawn)
  - `runtimeForHome(home: string): HarnessRuntime | null`
  - `spawnAgentCore(opts, owner, rt: HarnessRuntime)` — le runtime devient obligatoire.
- `ptyRouting.ts` : `ptyOutputTargets(s, fallback, all)` reçoit pour un PTY partagé `all` = étages de
  **son** hive ; `isSharedPtySpawn` utilise `isGodPtyId`.

Règles de migration (à appliquer à chaque usage) :
- `hive.`, `hookServer.`, `memory.`, `reflector.`, `control.`, `breaker.`, `workerWake.`, `costTotals.`,
  `ptyToAgent`, `worktree*`, `liveWorkers`, `preservedWorktrees` au niveau module → `rt.<x>`, où `rt`
  vient de l'émetteur, du PTY, ou d'une boucle `for (const rt of harnesses.all())`.
- Fonctions qui en dépendent (`teardownPty`, `informGod`, `finalizeWorkerWorktree`, `workerScratchDir`,
  `isFloorQuiet`, `lastCoordinationAt`, `lastWorkAt`, `ptyForAgent`, `looksStuck`, `buildHeartbeatDigest`,
  `godActionableInboxCount`, `reengageGod`, `runBreakerBeat`, `writeFleetSnapshot`, `archiveOrphanedAgents`,
  `processSpawnRequest`, `ephemeralWorkerTick`, `gcPreservedWorktrees`, `runWorkerWakeBeat`, `nudgeWorker`,
  `workerTokensUsed`, `healthCheckPtys`) prennent `rt: HarnessRuntime` en premier paramètre.
- `bootstrapHiveServices()` → contenu déplacé dans `HarnessRuntime.start()` + hooks `onStop` ;
  `armAlwaysOnBeats()` et `startEphemeralWorkerWatcher()` deviennent `armRuntimeBeats(rt)` /
  `startWorkerWatcher(rt)` appelés au démarrage d'un runtime, timers via `rt.addTimer`.
- Événements : tout `liveWebContents()?.send(...)` qui concerne un hive devient `rt.emit(...)`.
  `liveWebContents()` ne reste que pour `power:resume`, `app:closingTime` et ce qui n'a pas de hive.
- Workers éphémères : `owner` = un étage de `rt` (premier de `floorsOf`), plus `liveWebContents()`.
  `maxConcurrentWorkers` (config globale) s'applique **par hive** : compté sur `rt.liveWorkers`.
- Arrêt d'un runtime : `index.ts` enregistre via `rt.onStop` un nettoyage qui appelle `teardownPty(rt, id)`
  pour chaque PTY de ce hive (jamais `ptyManager.killAll()`, qui annule l'`exitHandler` et laisse
  `ptyToAgent`/worktrees sales), puis retire ses entrées de `ptyHive`.
- Env de spawn (`HIVE_ROOT`, `HIVE_SOCK`, `AGENT_DIR`, `MEMPALACE_PALACE_PATH`, `KG_*`…) depuis `rt` ;
  `OTEL_RESOURCE_ATTRIBUTES` ajoute `hive.key=<rt.key>`. Les écritures `process.env[...]` pour
  Crush/Qwen (~2807) deviennent des ajouts à l'env du spawn uniquement.
- `ClosingTimeController` et quit : itèrent sur `harnesses.all()` puis `harnesses.stopAll()`.
- Au boot (avant ce que fera T9) : attacher chaque étage restauré au runtime de `config.harnessHome`.

- [ ] **Step 1 : test de câblage** `test/hive-runtime-wiring.test.cjs` sur le source de `index.ts`
  (commentaires retirés) :
  - aucune déclaration module-level `new HiveManager(`, `new HookServer(`, `new MemoryManager(`,
    `new MemoryReflector(`, `new ControlRegistry(`, `new CircuitBreaker(`, `new WorkerWakeWatchdog(` ;
  - aucun accès `/(?<![\w.$])(hive|hookServer|memory|reflector|breaker|workerWake|costTotals)\./` ;
  - pas de `process.env\[[^\]]+\]\s*=` dans le chemin de spawn ;
  - `function bootstrapHiveServices` absent.
  `pty-routing.test.cjs` : PTY partagé avec `all` limité → n'envoie qu'aux étages fournis ;
  `isSharedPtySpawn({ id: 'pty-abcd1234-god' })` vrai.
- [ ] **Step 2 :** FAIL.
- [ ] **Step 3 :** migrer, sous-système par sous-système (services → timers/beats → workers → spawn/PTY
  → quit), en relançant `npm run typecheck:node` entre chaque.
- [ ] **Step 4 :** tests verts + typecheck + test:focused. Les tests source existants qui citent
  `hive.` au niveau module sont mis à jour pour la nouvelle forme, pas supprimés.
- [ ] **Step 5 :** commit `refactor(hive): services et timers portés par le runtime du hive`.

### Tâche 5 : IPC résolus par l'étage émetteur

**Files :**
- Modify : `src/main/index.ts` (handlers `hive:*` ~3949–4010 et ~4109–4116, `memory:reflectNow`,
  `hive:agentUsage|agentContext|agentConversation|textSearch`, `telemetry:*`, `control:*`, `workers:*`,
  `missions:*`, `pty:kill|write|resize|redraw|park|list`, `config:homeSync`, `config:get` (champ
  `harnessHome` = home de l'étage), `floor:harnessInfo`, `roster:*`, `scope:*`, `teams:*`, `team:*`)
- Test : `test/hive-runtime-wiring.test.cjs` (étendre), `test/floor-ipc-wiring.test.cjs`

**Interfaces :**
- Consumes : `runtimeForSender` (T4).
- Comportement sans runtime (étage sans repo) : lectures → valeur vide du type (`{ godId: null, agents: {} }`,
  `[]`, `''`, `null`) ; écritures → `{ ok: false, error: 'no hive' }`.
- `pty:*` : un étage ne peut agir que sur un PTY dont `runtimeForPty(id) === runtimeForSender(evt.sender)`
  (sinon `{ ok: false }` / no-op) ; `pty:list` ne liste que les PTY de son hive.
- `config:homeSync` renvoie `runtimeForSender(evt.sender)?.home ?? null` ; ajouter `floor:hiveKeySync`
  (sync) → `rt?.key ?? null`, exposé en preload.

- [ ] **Step 1 :** étendre le test de câblage : pour chaque handler listé, le corps contient
  `runtimeForSender(` et ne contient pas `readConfig().harnessHome` ; `config:homeSync` ne lit plus
  `readConfig().harnessHome`.
- [ ] **Step 2 :** FAIL. **Step 3 :** migrer + preload (`hiveKeySync`). **Step 4 :** verts + typecheck.
- [ ] **Step 5 :** commit `refactor(hive): IPC résolus par l'étage émetteur`.

### Tâche 6 : Renderer — ids PTY et orchestrateur par hive

**Files :**
- Modify : `src/renderer/src/hooks/useHive.ts` (`GOD_PTY`, auto-spawn ~409–473),
  `src/renderer/src/store/respawn.ts:97`, `src/renderer/src/components/AddAgentModal.tsx:464`,
  tout autre `` `pty-${...}` `` du renderer
- Test : `test/renderer-pty-ids.test.cjs` (nouveau, lecture de source)

**Interfaces :**
- Consumes : `ptyIdFor`, `godPtyIdFor` (T1), `window.api…hiveKeySync()` / `homeSync()` (T5).
- La clé est lue une fois au chargement de l'étage. La reprise (`respawn.ts`) recalcule toujours l'id via
  `ptyIdFor(key, a.id)` et ignore un `a.ptyId` persisté d'un autre format.

- [ ] **Step 1 :** test : aucun `` `pty-${ `` littéral restant dans `src/renderer/src` hors `shared/ptyIds.ts` ;
  `useHive.ts` importe `godPtyIdFor`.
- [ ] **Step 2 :** FAIL. **Step 3 :** migrer. **Step 4 :** verts + `npm run typecheck:web`.
- [ ] **Step 5 :** commit `feat(hive): ids PTY et orchestrateur propres à chaque hive`.

### Tâche 7 : Missions et triggers de contexte par hive

**Files :**
- Modify : `src/main/index.ts` (`syncMissions`, `armHeartbeat`, `syncContextTriggers`,
  `contextRunMap`/`stampContextRun`, `emitContextTrigger`, `ensureDefaultMissions`)
- Test : `test/missions-per-hive.test.cjs` (nouveau) sur une fonction pure extraite

**Interfaces :**
- Produces (pur, dans `src/main/missionTargets.ts`) :
  `missionTargets(to: string, runtimes: { key: string; godId: string | null; agentIds: string[] }[]): { key: string; agentId: string }[]`
  — `to` vide, `'god'` ou `'human'` → l'orchestrateur de chaque runtime qui en a un ; autre id → chaque
  runtime qui a cet agent ; aucun → `[]`.
- Les timers de missions restent globaux (un par mission) et, à chaque tir, itèrent sur `harnesses.all()`
  via `missionTargets`. Heartbeat : `isFloorQuiet(rt, …)` / digest par runtime.
- kv `triggers.context.lastRun` → `triggers.context.lastRun.<key>` ; migration : l'ancienne valeur est
  copiée sous la clé du hive `config.harnessHome` au premier accès, puis supprimée.
- `trigger:context` / `mission:autoCompact` / `missions:updated` : émis via `rt.emit` pour chaque runtime.

- [ ] **Step 1 :** tests de `missionTargets` : `'god'` avec 2 runtimes dont 1 sans orchestrateur → 1 cible ;
  `'alice'` présente dans 2 runtimes → 2 cibles ; `'bob'` absent → `[]`.
- [ ] **Step 2 :** FAIL. **Step 3 :** implémenter + câbler. **Step 4 :** verts + typecheck.
- [ ] **Step 5 :** commit `feat(hive): missions et triggers appliqués à chaque hive actif`.

### Tâche 8 : Réglages et données par agent qualifiés par hive

**Files :**
- Create : `src/main/agentKeys.ts`
- Modify : `src/main/config.ts` (`autoDeliveryPausedAgents`), `src/main/db.ts` (`command_history`),
  `src/main/index.ts` (`control:autoDelivery` ~4391, lecture ~5381, insertion/lecture d'historique),
  `src/main/telemetry.ts` (état indexé `key:agentId`)
- Test : `test/agent-keys.test.cjs` (nouveau)

**Interfaces :**
- Produces : `qualify(key: string, agentId: string): string` → `` `${key}:${agentId}` `` ;
  `migratePausedAgents(list: string[], legacyKey: string): string[]` (préfixe les entrées sans `:`, idempotent) ;
  `PersistStore.migrateCommandHistoryHarness(legacyKey: string): void` (ajoute la colonne `harness TEXT`
  si absente, remplit les `NULL` avec `legacyKey`) ; insert/lecture d'historique prennent `harness: string`.
- Migrations lancées une fois au boot avec `legacyKey = harnessKey(config.harnessHome)` (si défini).
- Télémétrie : le collecteur reste unique ; ses maps internes indexées par `qualify(hive.key, agent.id)`
  lu depuis l'attribut OTEL `hive.key` (T4) ; `telemetry:*` IPC qualifient avec le runtime de l'émetteur.

- [ ] **Step 1 :** tests : `migratePausedAgents(['god','abc12345:x'],'deadbeef')` →
  `['abc12345:x','deadbeef:god']` (trié) et idempotent ; base SQLite temporaire avec 2 lignes anciennes
  → après migration, `harness = legacyKey` ; deux hives avec `god` → l'historique de l'un ne remonte pas
  dans l'autre ; pause d'auto-livraison sur `god` du hive A n'affecte pas `god` du hive B (fonction de
  lecture `isAutoDeliveryPaused(key, agentId, list)`).
- [ ] **Step 2 :** FAIL. **Step 3 :** implémenter + câbler. **Step 4 :** verts + typecheck.
- [ ] **Step 5 :** commit `feat(hive): réglages et historique par agent propres à chaque hive`.

### Tâche 9 : Ouvrir un repo dans son hive, sans relance

**Files :**
- Modify : `src/main/index.ts` (`floor:chooseRepo` ~3853, `floor:openForRepo` ~3933, `floor:listRepos`,
  `config:changeHome`/`changeHarnessHome` ~3281–3395, `closeFloorsNotIn` (supprimer), `persistOpenFloors`
  + restauration au boot, fermeture de fenêtre → `harnesses.detach`), `src/preload/index.ts`,
  `src/renderer/src/components/FloorRepoPicker.tsx`, i18n
- Test : `test/floor-open-hive.test.cjs` (nouveau), `test/repo-harness.test.cjs` (inchangé, doit rester vert)

**Interfaces :**
- Produces (pur, `src/main/floorOpen.ts`) :
  `decideFloorOpen(repo: string, linked: string | null, activeHomes: string[], choice?: { hive: 'own' } | { hive: string }): { kind: 'open'; home: string; link: boolean } | { kind: 'ask'; activeHomes: string[] }`
  — repo lié → `open` dans son home ; non lié et `choice` fourni → `open` (`'own'` = `harnessForRepo`,
  sinon le home choisi, qui doit être dans `activeHomes`) ; non lié, sans choix, aucun hive actif →
  `open` avec `harnessForRepo` (pas de modale) ; non lié, sans choix, ≥ 1 hive actif → `ask`.
- `floor:chooseRepo(path, opts?: { hive?: 'own' | string })` → `{ ok: true } | { ok: false, chooseHive: { home: string; repos: string[] }[] } | { ok: false, focused: true } | { ok: false, error }`.
  Plus de `switchHarness` / `closes` / `confirmSwitch`, plus d'appel à `changeHarnessHome`.
- `floor:openForRepo` ne refuse plus les repos d'un autre hive : nouvelle fenêtre attachée à son hive.
- `config:changeHome` : s'applique au runtime de l'émetteur — `detach` de tous ses étages, copie,
  réécriture de toutes les entrées `repoHarnesses` vers l'ancien home, ré-`attach`, rechargement de ces
  étages ; les autres hives ne bougent pas. Plus de relance de l'app, y compris hors dev.
- `config.harnessHome` est mis à jour au dernier hive utilisé (sert de défaut à `resolveRepoHarness`).
- Restauration au boot : chaque repo de `openFloors` est attaché au home de `repoHarnesses[repo]`.
- UI `FloorRepoPicker` : sur `chooseHive`, une modale « Dans quel hive ouvrir ce repo ? » avec
  « Son propre hive » (par défaut) et une entrée par hive actif (« Rejoindre le hive de <repos> »),
  qui rappelle `chooseRepo(path, { hive })`.

- [ ] **Step 1 :** tests de `decideFloorOpen` (les 4 cas + home choisi absent d'`activeHomes` → `ask`) ;
  test de câblage : `floor:chooseRepo` ne contient plus `changeHarnessHome(` ni `switchHarness` ;
  `closeFloorsNotIn` absent ; `floor:openForRepo` ne contient plus `'this repo works in another harness'` ;
  le handler de fermeture de fenêtre appelle `harnesses.detach(`.
- [ ] **Step 2 :** FAIL. **Step 3 :** implémenter main + preload + UI. **Step 4 :** verts + typecheck + test:focused.
- [ ] **Step 5 :** commit `feat(hive): ouvrir plusieurs repos en parallèle, chacun dans son hive`.

### Tâche 10 : Vérification dans Electron

Pas de code, sauf corrections. Lancer en dev **dans un worktree séparé** si l'instance de l'utilisateur
tourne encore (Node 22, voir Global Constraints).

- [ ] Ouvrir repo A puis repo B (non lié) → modale ; choisir « son propre hive » → deux étages ouverts,
  deux orchestrateurs, aucun message/terminal/approbation de A visible dans B.
- [ ] Ouvrir repo C et choisir « rejoindre le hive de A » → C voit l'orchestrateur de A.
- [ ] Fermer B → son orchestrateur s'arrête, A et C continuent.
- [ ] Quitter et relancer → A, C (hive A) et B (s'il était rouvert) reviennent dans leurs hives.
- [ ] Mettre en pause l'auto-livraison de `god` dans A → celui de B n'est pas affecté.
- [ ] Noter tout écart, corriger, commit `fix(hive): …` par correction.
