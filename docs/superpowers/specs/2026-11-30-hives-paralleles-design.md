# Hives en parallèle — conception

Date : 2026-11-30
Statut : brouillon, à valider

## Intention

Pouvoir travailler sur plusieurs repos **en même temps** dans Ereboard. Aujourd'hui
l'app ne fait tourner qu'un seul hive (`config.harnessHome`) : ouvrir un repo lié à
un autre hive ferme les autres étages et relance l'app (`floor:chooseRepo`,
`changeHarnessHome`, `src/main/index.ts` ~3293/3862) ; `floor:openForRepo` refuse
(« this repo works in another harness »).

L'utilisateur veut pouvoir choisir, repo par repo :
- **reliés** : plusieurs repos dans le même hive, leurs équipes se parlent via le même
  orchestrateur (déjà possible aujourd'hui, un hive accueille plusieurs rosters) ;
- **isolés** : chaque repo dans son propre hive, avec son orchestrateur, sa mémoire, ses
  messages — et ces hives tournent **simultanément**.

Un orchestrateur (god) par hive actif est voulu : « c'est le principe du logiciel ».

## Objectifs

1. Plusieurs hives actifs en même temps dans un seul process Electron.
2. Chaque étage (fenêtre) est rattaché à **son** hive : toutes ses requêtes IPC et tous
   les événements qu'il reçoit concernent ce hive seulement.
3. À l'ouverture d'un repo pas encore lié : choisir « son propre hive » (défaut) ou
   « rejoindre le hive de <repo déjà ouvert> ».
4. Plus de relance de l'app pour changer de hive.
5. Supprimer les fonctionnalités Slack, webhooks et plafonds de dépense (non utilisées
   — l'utilisateur est sur abonnement, pas en mode API), en première étape.

## Non-objectifs

- Les **onglets** (étages dans une même fenêtre, avec choix onglet / fenêtre à
  l'ouverture et détachement). Projet séparé, qui suivra celui-ci et se branchera dessus.
- Déplacer un repo d'un hive à un autre après coup (hors réglage existant).
- Communication entre deux hives isolés.

## Anti-objectifs (échec même si « ça marche »)

- Un événement d'un hive qui s'affiche dans l'étage d'un autre hive (terminal, message,
  coupe-circuit, demande d'approbation, avatar).
- Un agent d'un hive qui écrit dans l'inbox, la mémoire ou le palace d'un autre.
- Fermer l'étage d'un hive qui tue les agents d'un autre hive.
- Régresser le cas mono-hive actuel (un seul repo ouvert doit se comporter comme avant).

## Contraintes

- `index.ts` fait ~5 700 lignes ; `hive` y est utilisé ~110 fois.
- Les ids d'agent se répètent d'un hive à l'autre (`god`, PTY `pty-god` fixe,
  `registry.godId` unique par hive).
- Node 22 pour lancer l'app (voir mémoire projet).
- Aucune donnée existante ne doit être perdue : les hives sur disque
  (`~/ereboard/<repo>`, ancien `harnessHome`) et `config.repoHarnesses` restent valides.

## Approches envisagées

- **A. Plusieurs hives simultanés (retenue).** Le process principal gère N
  « runtimes de hive », un par dossier home actif ; chaque étage est lié au sien.
  Garde le modèle actuel (un hive = un groupe de repos qui collaborent sous un
  orchestrateur), isolement réel (git, mémoire, socket, orchestrateur séparés).
  Coût : refactor de tout ce qui est aujourd'hui singleton dans `index.ts`.
- **B. Un seul hive cloisonné par repo.** Étiqueter chaque agent avec son repo, un
  orchestrateur par repo, routeur qui bloque entre repos non reliés. Moins de
  plomberie dupliquée, mais hive multi-orchestrateur à inventer, isolement partiel
  (un seul git, un seul palace), et casse le modèle « un repo ↔ un hive ». Écartée.
- **C. Plusieurs instances de l'app.** Conflits sur SQLite (`userData/harness.db`) et
  la config partagée. Écartée.

Choix de l'utilisateur : A.

## Conception

### Étape 0 — Supprimer Slack, webhooks et plafonds de dépense

Retirer entièrement : `src/main/slack.ts`, `src/main/slack-trigger.cjs`,
`src/main/webhook.ts`, `resources/md-slack-reply.cjs` (+ son entrée `extraResources`
dans `electron-builder.yml` et `tools/copy-main-assets.cjs`), les serveurs et timers
associés dans `index.ts` (`slackServer`, `slackReplyServer`, `slackDone*`,
`webhookServer`, `webhookDoneTimer`, `reconcileWebhookServer`, `MD_SLACK_REPLY_CONFIG`),
leurs IPC/preload, l'UI (`WebhooksSection`, parties Slack de `TriggersTab` /
`SettingsModal` / etc.), les clés i18n, les clés de config, les tests
`test/slack.test.cjs` et `test/webhook-endpoints.test.cjs`, et les clés kv
`triggers.webhook.*`. L'historique des triggers (`triggerHistory.ts`) reste s'il sert
encore aux missions / triggers de contexte, sinon il part aussi. Le builder vérifie
chaque référence restante (`grep -i slack|webhook`), y compris dans le skill
`resources/skills/capabilities/SKILL.md`, `integrationBroker.ts`, `knowledge.ts`,
`hire.ts`, `hiddenClaude.ts`, `telemetry.ts`, `taskLedger.ts`, `triggers.ts`.
Les configs existantes contenant ces clés doivent continuer à se charger (clés
ignorées).

**Plafonds de dépense** : retirer aussi `costCapUsd`, `costCapTokens`,
`agentTokenCaps` (config, IPC `setAgentTokenCap` & co, UI), et les déclencheurs du
coupe-circuit fondés sur le coût / les tokens (cap $ et cap tokens). Le coupe-circuit
**comportemental** reste (appels d'outils identiques répétés, tempêtes d'erreurs API,
absence de progrès) : il protège contre les agents qui tournent en rond, abonnement ou
pas — mon choix. `maxConcurrentWorkers` reste aussi (ce n'est pas un plafond de
dépense) et s'applique **par hive** — mon choix, cohérent avec l'isolement. L'affichage
des coûts estimés (`costLifetime.ts`, ledger) n'est pas touché.

Livrable autonome : committé et vérifiable avant la suite.

### Étape 1 — Le runtime de hive

Nouveau module (ex. `src/main/harnessRuntime.ts`) : une classe qui regroupe **tout ce
qui est par hive**, construite pour un `home` fixe (plus de `getHome()` paresseux
vers la config globale) :

| Contenu du runtime | Aujourd'hui |
|---|---|
| `HiveManager` (registre, routeur, sidecars proxy, provisioning) | `hive` :244 |
| `HookServer` (`<home>/hive/hooks.sock`) | `hookServer` :320 |
| mémoire MemPalace (`<home>/palace`) + reap | `memory` :329 |
| `reflector` | :350 |
| état du coupe-circuit / ledger, `control`, `workerWake` (clés par agentId) | :254/:280/:317 |
| timers fleet / breaker / réveil workers / santé des hooks | `armAlwaysOnBeats` :5523 |
| surveillance `spawn-requests` des workers éphémères + GC | :4862/:5082 |
| `costTotals` (`cost-ledger.jsonl`) | :1312 |
| bookkeeping worktrees / workers (`worktreePaths`, `liveWorkers`, …) | :382–447 |
| `ptyToAgent` de ce hive | :237 |
| rosters (`roster.json`, `rosters/`), `teams/` | :296/:3582 |

Le runtime expose `start()` / `stop()`. `stop()` est une **vraie** extinction :
routeur, hooks, mémoire, reflector, timers, watchers, sidecars proxy
(`stopAllProxyBridges`), télémétrie de ce hive, et `teardownPty` pour chacun de ses
PTY (pas `killAll`, qui laisse `ptyToAgent` / `worktreePaths` / `liveWorkers` sales et
annule l'`exitHandler` — bugs constatés sur le chemin de changement de hive actuel,
corrigés par ce découpage).

Un registre global `HarnessRegistry` : `home → runtime`, avec la liste des étages
liés. Le premier étage d'un hive démarre son runtime ; **la fermeture du dernier
étage d'un hive arrête son runtime** (orchestrateur et agents compris) — mon choix,
cohérent avec « fermer l'app arrête tout » aujourd'hui. Les autres hives ne sont pas
touchés.

Reste **app-global** (un seul exemplaire) : `ptyManager`, `persist` (SQLite),
`knowledge`, `integrationBroker`, gestion de l'énergie (keepAwake, powerMonitor),
`closingTime` (quitter l'app arrête tous les runtimes), le récepteur OTLP de
`telemetry` (l'état par agent devient indexé par hive).

### Étape 2 — Rattacher étages, IPC et événements au bon hive

- `FloorRegistry` stocke `webContents.id → { repo, home }`. Le `home` d'un repo vient de
  `config.repoHarnesses` (via `harnessForRepo`).
- **IPC :** tous les handlers `hive:*`, `memory:*`, `control:*`, `telemetry:*`,
  `workers:*`, `kg:*` concernés, `roster:*`, `teams:*`, `team:*`, `pty:spawn`,
  `config:homeSync`, `floor:harnessInfo` résolvent le runtime via `evt.sender`
  (helper unique du genre `runtimeFor(evt)`), plus via `readConfig().harnessHome`. Un
  étage sans repo (pas encore choisi) n'a pas de runtime : les handlers renvoient
  vide / « pas de hive ».
- **Événements :** chaque runtime émet **uniquement** vers les étages de son hive
  (tous), et non plus vers `liveWebContents()` / `mainWindow`. Un hive sans étage
  n'émet rien (son runtime est de toute façon arrêté). `liveWebContents()` ne sert plus
  qu'aux événements réellement globaux (ex. `power:resume`, `app:closingTime`), et
  `mainWindow` ne garde de rôle spécial que pour la géométrie persistée. Concerne au
  moins : `hive:message`, `hive:degraded`,
  `hive:terminalHandoff`, `hive:contextUpdate`, `hive:hookEvent`,
  `control:approvalRequest`, `control:breakerState`, `hive:agentSpawned`,
  `hive:agentArchived`, `telemetry:event`, `missions:updated`, `trigger:context`,
  `mission:autoCompact`, `power:resume` (celui-ci peut aller à tous).
- **PTY :** les ids et les clés d'agent sont qualifiés par le hive pour éviter les
  collisions (l'orchestrateur n'est plus `pty-god` fixe mais propre à chaque hive). Le
  PTY de l'orchestrateur reste « partagé » mais seulement entre les étages de **son**
  hive (`ptyRouting.ts`, `isSharedPtySpawn`). Les workers éphémères sont rattachés à un
  étage de leur hive, plus à la fenêtre au focus.
- **Spawn des agents :** toutes les variables d'environnement par hive (`HIVE_ROOT`,
  `HIVE_SOCK`, `AGENT_DIR`, `MEMPALACE_PALACE_PATH`, `OTEL_RESOURCE_ATTRIBUTES`…)
  viennent du runtime. `OTEL_RESOURCE_ATTRIBUTES` porte le hive en plus de `agent.id`.
  Les mutations de `process.env` pour Crush / Qwen (:2807) deviennent locales au spawn.
- **Orchestrateur :** l'auto-spawn dans `renderer/src/hooks/useHive.ts:409–473` utilise
  le home de l'étage (`config:homeSync` résolu par sender) et l'id d'orchestrateur de
  son hive.
- **Missions et triggers de contexte :** restent dans la config globale et
  s'appliquent à **chaque runtime actif** (une mission « vers god » part vers
  l'orchestrateur de chaque hive) — mon choix, le plus simple et cohérent avec « chaque
  hive a son orchestrateur ». Une mission adressée à un autre agent part vers chaque
  hive actif qui a un agent de cet id, et est ignorée pour les autres (pas d'erreur).
  Le heartbeat et `isFloorQuiet` sont évalués **par hive** : le planificateur reste
  global et itère sur les runtimes actifs. Les clés kv d'état
  (`triggers.context.lastRun`) deviennent par hive.
- **Réglages et données indexés par id d'agent** (`config.autoDeliveryPausedAgents`, `command_history.agent_id` en SQLite, et tout autre
  stockage app-global indexé par agent que le builder trouve) : qualifiés par le hive,
  pour que mettre en pause l'orchestrateur du hive A n'affecte pas celui du hive B.
  Migration des valeurs existantes : elles sont rattachées au hive qui était
  `config.harnessHome` au moment de la migration (le seul qui tournait jusqu'ici) —
  mon choix.

### Étape 3 — Ouvrir un repo dans son hive, sans relance

- `floor:chooseRepo` et `floor:openForRepo` ne changent plus jamais de hive global :
  ils lient l'étage au hive du repo et démarrent son runtime si besoin. Le chemin
  `switchHarness` (confirmation « les autres étages vont se fermer »),
  `closeFloorsNotIn` et la relance disparaissent.
- **Repo pas encore lié** : l'UI propose « Son propre hive » (défaut, comportement
  actuel de `resolveRepoHarness`) ou « Rejoindre le hive de <repo> » parmi les hives
  actuellement actifs. Le choix est enregistré dans `config.repoHarnesses`.
- **Repo déjà lié** : s'ouvre directement dans son hive, en parallèle des autres.
- `config.harnessHome` ne désigne plus « le » hive actif : il devient le hive par défaut
  / dernier utilisé (pour l'onboarding et `resolveRepoHarness` règle 3).
  `config:changeHome` (déplacer le dossier d'un hive) s'applique au hive de l'étage
  appelant, pour **tous les repos de ce hive** : arrêt de ce runtime, copie, réécriture
  de toutes les entrées `config.repoHarnesses` qui pointaient vers l'ancien dossier,
  redémarrage, rechargement de tous les étages de ce hive. Les autres hives ne sont pas
  touchés — mon choix.
- La restauration des étages ouverts au démarrage (`persistOpenFloors`) rouvre chaque
  repo dans son hive.

## Ce qui est laissé au builder

- Découpage exact du runtime, noms, et ordre de migration des ~110 appels à `hive`.
- Format des ids PTY qualifiés et de la clé de hive (chemin, hash court…).
- Forme de l'UI du choix « propre hive / rejoindre », tant qu'elle apparaît à
  l'ouverture d'un repo non lié.
- Le sort de `triggerHistory.ts` après suppression des webhooks.

## Vérification attendue

- Tests unitaires existants verts (2 tests échouaient déjà sur main :
  model-catalog-remote, model picker).
- Typecheck node + web.
- Parcours manuel dans Electron : deux repos isolés ouverts en même temps, chacun avec
  son orchestrateur, sans fuite d'événements ; un troisième repo qui rejoint le hive du
  premier ; fermeture du dernier étage d'un hive sans effet sur l'autre ; redémarrage de
  l'app qui rouvre tout dans les bons hives.
