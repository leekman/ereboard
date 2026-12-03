# Agent PO — concevoir dans Ereboard

Date : 2026-12-03
Statut : à valider

## Intention

Aujourd'hui, pour une grosse feature ou un brainstorm, l'utilisateur travaille dans un
terminal Claude Code à part (avec superpowers) jusqu'à obtenir un plan, puis passe sur
Ereboard et donne le chemin du plan au lead. Le lead refait alors son propre découpage,
parce que rien ne lui dit que le plan est déjà validé, ni dans quelle forme il est écrit.

Deux défauts : deux chemins au lieu d'un, et un plan qui ignore ce qu'Ereboard sait faire
(un lead, des workers, des worktrees isolés, du parallélisme, des workers temporaires).

But : un **agent PO** dans chaque étage, avec qui l'utilisateur brainstorme et conçoit
spec et plan directement dans l'app. Le PO connaît la mécanique d'Ereboard et découpe en
conséquence, puis remet le plan au lead, qui reste l'unique orchestrateur.

## Objectifs

1. Un agent PO **permanent** dans chaque étage, affiché **au-dessus du lead** dans la
   liste des agents (place à l'écran, pas hiérarchie).
2. Une action **« Nouveau sujet »** sur le PO qui repart d'une session vierge.
3. Une méthode de conception **embarquée dans le prompt du PO** (pas de dépendance à
   superpowers ni à Claude Code) : comprendre le pourquoi, poser une question à la fois,
   proposer des approches, écrire une spec puis un plan.
4. Un **format de plan Ereboard** : tâches fines, regroupées en lots parallélisables,
   dépendances explicites, fichiers touchés, définition de fini, et agents temporaires
   proposés quand c'est pertinent.
5. Un **passage de relais PO → lead** déclenché par l'utilisateur : un bouton « Send plan
   to lead » sur la carte du PO, qui envoie un message typé « plan à exécuter ». Sens unique.
6. Le lead **relit** le plan au regard de l'état réel (agents présents, travaux en cours,
   conflits), garde le découpage par défaut, et justifie sur `board.md` tout écart.
7. Des **dépendances entre cartes** dans le kanban (`tasks.json` et `TasksKanban`).
8. Le **retrait du prep assistant** (`is_assistant`), code mort que le PO remplace.

## Non-objectifs

- Le PO n'exécute rien et ne modifie pas le code du repo.
- Pas de conversation lead → PO : le lead ne lui écrit pas, ne lui assigne rien, ne le
  relance pas aux heartbeats.
- Pas de plusieurs PO par étage ni de conceptions simultanées dans un même étage.
- Pas de déclenchement automatique d'une carte quand ses dépendances passent à `done`
  (le lead s'en charge, voir « Laissé au constructeur »).
- Pas d'import de plans superpowers existants (le lead sait déjà lire un chemin).

## Anti-objectifs (échec même si « ça marche »)

- Le PO devient un second orchestrateur : il dispatche, crée des cartes, lance des
  workers, ou négocie avec le lead.
- Le lead réécrit silencieusement le plan et on retrouve la réanalyse complète.
- Le PO apparaît comme une ressource du lead (dispatch, heartbeat, broadcast, parking,
  « Composer l'équipe »).
- Le plan part au lead sans que l'utilisateur ait cliqué « Send plan to lead » (garanti
  par l'app, pas par le prompt).
- Un étage sans PO lancé consomme un process d'agent en permanence.

## Contraintes

- Cœur en Rust (`rust/core`), interface React (`src/renderer`), app Tauri 2.
- Règle du hive : un agent n'écrit que dans son propre dossier `agents/<id>/` ; seul le
  process principal commite le hive ; le routeur déplace `outbox/` → `inbox/`.
- Le god (lead) a pour `cwd` le `harnessHome` et peut être partagé par plusieurs étages
  d'un même hive : il peut recevoir des plans de plusieurs PO.
- Multi-CLI : le PO tourne avec le provider choisi (Claude Code, Codex, Gemini, OpenCode,
  custom). Le prompt ne suppose ni skills ni plugin.
- Tests golden des prompts (`rust/core/src/hive/golden.*`, `tests/golden.rs`) à mettre à
  jour.
- Interface en anglais (`en.json`), docs en français.

## Approches envisagées

- **1. Une nouvelle sorte d'agent « PO », sur le modèle du prep assistant (retenue).**
  Drapeau `is_po` dans `AgentMeta`/registre, prompt dédié dans `texts.rs`, exclusions
  dans le routeur et l'interface. Les règles décidées (sens unique, hors ressources du
  lead, place fixe) sont garanties par l'app.
- 2. Un agent ordinaire avec rôle prédéfini et un skill `ereboard-po` : très peu de code,
  mais le lead le traite comme un worker et le sens unique ne tient que par convention.
  Écartée : contraire à « le PO n'est pas une ressource du lead ».
- 3. Transformer le prep assistant en PO : le fil vers le lead existe, mais le prep
  assistant enrichit des consignes courtes sans conversation. Écartée : brouille deux
  rôles. On réutilise en revanche sa plomberie (voir Retrait).

## Conception

### Le PO dans l'étage

- Un PO par étage (par repo, ou par périmètre en mode monorepo : voir « Laissé au
  constructeur »). Id stable dérivé de l'étage, par ex. `po-<floorKey>`.
- `cwd` : la racine du repo de l'étage, **sans worktree** (il ne modifie pas le code).
- **Démarrage paresseux** (mon choix) : la carte du PO est toujours là, mais son terminal
  n'est lancé qu'au premier clic ou au premier « Nouveau sujet ». Après un redémarrage
  de l'app, la carte du PO affiche Start, et Start reprend la dernière session (`resume`).
- Provider et modèle : ceux par défaut de l'app, modifiables comme pour un autre agent.
- Affichage : toujours en tête de la liste des agents, au-dessus du lead, avec un libellé
  « PO » distinct.
- **« Nouveau sujet »** : tue le PTY et relance une session vierge (sans `resume`). Ça
  marche quel que soit le provider, contrairement à `/clear`. Confirmation si une
  conversation est en cours.

### Méthode embarquée (prompt du PO)

Nouveau texte `L_PO` dans `texts.rs`, qui remplace `L_ASSISTANT`. Il décrit :

1. **Le rôle** : partenaire de conception de l'utilisateur, pas exécutant. Ne modifie
   pas le code, ne lance pas de worker, ne crée pas de carte.
2. **La méthode** : comprendre le pourquoi avant le comment ; lire le code avant de
   demander ; une question à la fois ; proposer 2-3 approches avec une recommandation ;
   restituer au fur et à mesure ; écrire la spec, la faire valider, puis écrire le plan.
3. **La mécanique d'Ereboard**, pour découper :
   - un lead qui dispatche, des workers nommés (roster de l'étage), des workers
     temporaires lançables par le lead (`spawn-requests`, worktree isolé par défaut) ;
   - les agents en parallèle travaillent dans des worktrees séparés : deux tâches d'un
     même lot ne doivent pas toucher les mêmes fichiers ;
   - le roster actuel est lisible dans `registry.json` / `fleet.json` (lecture seule).
4. **Le format du plan** (ci-dessous) et où l'écrire.
5. **Le passage de relais** : le PO n'envoie rien lui-même. Quand le plan est prêt, il
   dit à l'utilisateur de cliquer « Send plan to lead ».
6. **Ne pas modifier le code** : il n'écrit que dans son dossier de plans. (Garde-fou par
   le prompt seulement en v1 ; un blocage par les permissions de chaque CLI viendra si le
   PO déborde.)

### Où vivent spec et plan

Dans le dossier propre du PO dans le hive (règle « single-writer », décision de
l'utilisateur) : `agents/<po-id>/plans/<AAAA-MM-JJ>-<sujet>/spec.md` et `plan.md`. Le
process principal les commite avec le hive. Le lead et les workers les lisent par chemin
absolu. Le repo de l'utilisateur reste propre.

Comme ces fichiers ne sont pas dans le repo, l'app doit permettre de les relire : la carte
(ou le panneau) du PO liste les sujets avec leurs liens « Spec » et « Plan », qui s'ouvrent
en lecture dans l'app (réutiliser l'éditeur/visionneuse existant, au choix du
constructeur).

### Format du plan

Markdown lisible, avec un bloc structuré par tâche que le lead sait lire sans ambiguïté :

```markdown
# Plan : <titre>
Spec : <chemin de spec.md>

## Lot 1 — <nom> (en parallèle)

### T1 — <titre>
- Dépend de : —
- Agent : <nom d'un agent du roster> | temporaire (provider, modèle, isolé oui/non)
- Fichiers : <chemins touchés>
- Objectif : …
- Livrable : …
- Fini quand : …

### T2 — …

## Lot 2 — <nom> (après le lot 1)
### T3 — …
- Dépend de : T1, T2
```

Les ids `T<n>` sont uniques dans le plan ; un lot regroupe des tâches sans dépendance
entre elles et sans fichier commun.

### Passage de relais PO → lead

- **C'est l'app qui envoie, pas le PO.** Le bouton « Send plan to lead » (sur un sujet
  dont `plan.md` existe) fait écrire par le process principal **un** message vers le god :
  `from: <po-id>`, `to: "god"`, `act: "request"`, `subject: "Plan: <titre>"`, un champ
  `kind: "plan-handoff"` (à ajouter à `HiveMessage`), et dans `body` les chemins de
  `plan.md` et `spec.md`. Confirmation avant envoi ; un sujet déjà envoyé l'indique.
- **Le routeur garantit le sens unique** : tout message trouvé dans l'`outbox/` d'un PO est
  refusé (journalisé dans `log.jsonl`) ; tout message adressé à un PO est refusé ; le
  broadcast exclut le PO.
- Le PO ne draine pas d'inbox (pas de nudge « 📬 inbox », pas de hook Stop d'inbox).

### Côté lead

Nouvelle règle dans `L_GOD`, déclenchée par un message `kind: "plan-handoff"` :

1. Lire `plan.md` (et `spec.md` au besoin), pas réanalyser le sujet.
2. Le confronter à l'état réel : agents présents et leur charge, travaux en cours qui
   touchent les mêmes fichiers.
3. Garder le découpage du PO par défaut. Écarts permis seulement s'ils sont justifiés
   par l'état réel (ex. réutiliser un agent actif du bon rôle au lieu d'un temporaire,
   décaler un lot qui entre en conflit). Chaque écart : une ligne sur `board.md`.
4. Créer une carte par tâche, avec `dependsOn` et `planRef`, assignée selon le plan.
5. Dispatcher les tâches dont les dépendances sont `done` ; lancer les temporaires via
   `spawn-requests` ; dispatcher la suite au fil des `done`.
6. Un trou dans le plan → question à l'utilisateur sur ASK ME (`humanQA`), jamais au PO.

Le lead n'adresse jamais de message au PO et ne le compte pas dans le roster
disponible (le prompt le dit ; le routeur le garantit).

### Kanban : dépendances

- Carte : champs optionnels `dependsOn: string[]` (ids de cartes) et
  `planRef: { poId: string, slug: string, taskId: string }` (lu via `hive:poPlanFile`, qui
  refuse les chemins arbitraires).
- `merge_task_ledger` conserve ces champs comme les autres (vérifier qu'ils passent).
- `TasksKanban` : une carte `todo` dont une dépendance n'est pas `done` affiche « waiting
  on T1, T2 » (et se distingue visuellement) ; le détail de carte liste les dépendances
  et le lien vers le plan.
- Dépendance vers un id inexistant : affichée comme telle, sans bloquer l'affichage.

### Retrait du prep assistant

Rien ne crée plus d'assistant aujourd'hui ; il reste le drapeau et ses exclusions. Le PO
reprend cette plomberie :

- `is_assistant` → `is_po` dans `AgentMeta` (`types.rs`), `mod.rs`, `store.ts`,
  `broadcast.ts`, `parking.ts`, `composeTeamFlow.ts`, `useHive.ts`, `agentRole.ts`,
  `CommandCenterPanel.tsx`, `cth.ts`, `scopeFlow.ts`.
- `L_ASSISTANT` et la persona « prep assistant » supprimés ; `L_PO` ajouté.
- Données existantes : un `isAssistant` lu sur disque est ignoré (lecture lenient), pas
  de migration.
- Golden tests régénérés.

## Laissé au constructeur

- Le nom exact de l'id du PO et la clé d'étage.
- Mode monorepo : un PO par étage (ma recommandation) plutôt que par périmètre ; le PO
  sait lire les périmètres pour orienter le découpage.
- Comment l'app détecte qu'un plan est prêt (présence de `plan.md` suffit a priori).
- La présentation visuelle des cartes en attente et du libellé « PO ».
- Un réveil du lead quand une carte passe à `done` et débloque d'autres cartes : le
  heartbeat existant peut suffire ; à évaluer.

## Décisions de la revue

- Spec et plan dans le hive (dossier du PO), relus via l'app.
- Envoi au lead uniquement par le bouton de l'app ; le PO ne peut rien envoyer.
- « Ne pas modifier le code » tenu par le prompt en v1.
