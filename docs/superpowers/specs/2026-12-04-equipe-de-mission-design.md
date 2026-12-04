# Équipe de mission — conception

Date : 2026-12-04

## Intention

Aujourd'hui, « Composer l'équipe » lit le dépôt et propose l'équipe idéale **pour le projet**, de façon permanente. L'utilisateur veut un second usage : décrire un **besoin ponctuel**, par exemple « monter le projet de PHP 7.4 à 8.3 ». L'analyse lit alors le code à la lumière de ce besoin et propose l'équipe **pour faire ce travail-là** : un agent qui audite les packages Composer, un qui modifie le code, un qui fait tourner tests et outils, un QA.

C'est une équipe **one-shot**, pour un chantier trop gros pour un seul agent. Elle **remplace** l'équipe habituelle le temps de la mission, puis disparaît, et l'équipe habituelle revient.

## Objectifs

- Dans la modale « Composer l'équipe », un choix **Équipe du projet** (comportement actuel, inchangé) / **Mission**.
- En mode Mission, un champ **« Décris ton besoin »**, obligatoire. L'analyse, auto ou manuelle (copier/coller du prompt), compose l'équipe à partir du besoin **et** du code.
- **Lancer la mission** :
  1. sauvegarde l'équipe habituelle de l'étage et la met de côté ;
  2. lance directement les agents de mission cochés, sans passer par la revue agent par agent d'AddAgentModal.
- Un **bandeau de mission**, visible tant que la mission dure, avec le besoin et un bouton **Terminer la mission**.
- **Terminer la mission** :
  1. demande confirmation ;
  2. congédie les agents de mission ;
  3. rappelle l'équipe d'avant, avec ses files de messages.
- La mission survit à un redémarrage de l'app : le bandeau et l'état de mission sont restaurés.

## Non-objectifs

- Plusieurs missions simultanées sur un même étage. Une seule mission à la fois, et pendant une mission « Composer l'équipe » est désactivé.
- Garder ou réutiliser une équipe de mission après sa fin.
- Une mission dans un onglet ou un étage séparé : un étage correspond à un dépôt, on ne touche pas à ce modèle.
- Changer le plafond de taille d'équipe : `TEAM_SIZE.max` = 12 s'applique aussi aux missions.

## Anti-objectifs (échec même si « ça marche »)

- **Perdre l'équipe habituelle**, totalement ou en partie (agents, files de messages), en entrant ou en sortant de mission. C'est le risque principal.
- **Une mission qui ne dépend pas du besoin** : une équipe générique « projet » avec un libellé de mission collé dessus.
- Le mode « Équipe du projet » change de comportement.
- Le Loremaster (PO) ou le lead (god) disparaissent pendant la mission : ils restent sur l'étage.
- Perdre le livrable de la mission (branches des worktrees de mission) au congé des agents.

## État actuel (ce sur quoi on s'appuie)

- **Modale** : `src/renderer/src/components/ComposeTeamModal.tsx`. Elle a des onglets `auto` et `manual`, des étapes `idle → analyzing → questions → proposal → written`, et des modes `normal` et `scratch` (`composeTeamMode` dans le store). La logique pure est dans `composeTeamFlow.ts`.
- **Prompt** : `buildTeamPrompt` dans `src/shared/teamPrompt.ts`. Il est **dupliqué** dans `rust/shared-rs/src/port.rs`, exposé en napi `buildTeamPrompt` dans `rust/shared-rs/src/lib.rs`. Le core Rust (`rust/core/src/team_composer.rs`) filtre l'entrée du renderer avec `sanitize_team_input` et `TeamInputCaps`, et lance l'analyse cachée. Un champ ajouté à `TeamPromptInput` doit passer par ces **trois** endroits, plus les tests.
- **Mise de côté et rappel d'une équipe** : `switchScope` et `resumeSavedTeam` (`scopeFlow.ts`), branchés dans `store/scopeActions.ts` (`applyFloorScope`, `resumeTeam`). Le stockage est dans `rust/core/src/team_store.rs` :
  - `<home>/teams/<repoSlug>/floor.json` contient `{ enabled, scope, teamId? }` ;
  - un fichier par équipe mémorisée, avec ses agents (entrées « slim ») et ses files de messages.

  `switchScope` sait déjà sauvegarder l'équipe sortante, couper les PTY (worktrees gardés), retirer les cartes en relisant les files, et gérer les PTY qui refusent de mourir. Aujourd'hui, la mémorisation n'est active qu'en mode monorepo (`remembersTeams`) et elle est indexée par périmètre (`scope`).
- **Spawn depuis un manifeste hire@1** : aujourd'hui, il passe uniquement par `AddAgentModal.submit` (composant React, `window.cth.spawnPty`). `respawnAgent` (`store/respawn.ts`) relance une entrée sauvegardée.

## Approches envisagées

- **A. Mode mission intégré (retenu par l'utilisateur).** Choix Mission dans la modale, mise de côté automatique de l'équipe habituelle, bandeau, « Terminer la mission » qui congédie et rappelle. On réutilise la mécanique mise de côté / rappel, et elle fonctionne aussi hors mode monorepo. C'est le plus gros chantier, mais il correspond exactement au besoin « à la place, puis on revient ».
- **B. Champ besoin + « Repartir de zéro ».** Peu de code, mais l'utilisateur met de côté et rappelle son équipe à la main. Le risque de perdre l'équipe d'origine est élevé. Écarté.
- **C. Mission dans un onglet à part.** Il faudrait deux étages sur le même dépôt, ce qui casse le modèle étage = dépôt. Écarté.

## Conception

### 0. Qui mène la mission (décidé par l'utilisateur)

Rien de spécial : le flux habituel s'applique. Le Loremaster conçoit et planifie avec l'utilisateur, puis « Send plan to lead ». Le lead orchestre les workers, qui sont ici les agents de mission. Pas de message de lancement automatique, pas de chef de mission dans l'équipe composée. Le Loremaster et le lead ne sont jamais mis de côté ni congédiés par la mission.

### 1. Prompt de mission

`TeamPromptInput` gagne un champ optionnel `mission?: string`, le besoin brut de l'utilisateur. Une limite (`MAX_MISSION`, de l'ordre de 2000 caractères comme `MAX_AGENT_REQUEST`) est appliquée à trois endroits : en TS, dans `sanitize_team_input` côté core, et dans le port shared-rs.

Quand `mission` est présent, `buildTeamPrompt` change de cadrage :
- **Objectif** : composer l'équipe qui va **réaliser cette mission** dans ce dépôt. Les rôles se déduisent des étapes du travail, et le code sert à les concrétiser. Chaque `goal` cite les chemins, packages ou commandes concernés **par la mission**.
- **Besoin** : il est cité entre délimiteurs, comme une description et non une instruction, sur le modèle de `buildAgentDraftPrompt`.
- **Taille** : la même règle `TEAM_SIZE`, ramenée à la mission. Une petite mission donne une petite équipe.
- **QA / Reviewer** : toujours obligatoire.
- **Agents existants** : la liste n'est **pas** envoyée, puisque l'équipe de mission remplace l'équipe en place.
- **Premier tour** : jusqu'à 3 questions possibles, par exemple sur la version cible ou la stratégie. Le tour 2 reprend la mission.
- Le reste ne change pas : périmètre monorepo, modèles et effort par rôle, spécification hire@1.

Sans `mission`, le prompt reste **identique octet pour octet** à l'actuel. Un test le vérifie.

### 2. Modale

- Un sélecteur **Équipe du projet / Mission**, au-dessus des onglets auto et manuel. Il est réinitialisé à chaque changement de sélection, comme `switchTab`.
- En mode Mission :
  - une zone de texte « Décris ton besoin », obligatoire pour Analyser et pour Copier le prompt ;
  - le besoin est envoyé dans `promptInput`, avec `existingAgents: []` ;
  - à l'étape `proposal`, le bouton d'action devient **Lancer la mission**, à la place de l'écriture des fichiers hire puis d'« Importer maintenant ».
- Le mode Mission est indisponible quand une mission est déjà en cours.

### 3. État de mission (persistant)

Un état par étage, stocké côté main :
- le besoin (texte) ;
- l'id de l'équipe habituelle sauvegardée (ou rien si l'étage était vide) ;
- les ids des agents de mission ;
- la date de début.

Il permet de restaurer le bandeau au démarrage et de savoir quels agents congédier à la fin. Proposition : le stocker dans `floor.json` sous une clé `mission`, validée dans `team_store.rs` comme le reste. Le constructeur peut choisir un fichier voisin s'il le juge plus propre.

### 4. Lancer la mission

Ordre des opérations, qui protège l'équipe habituelle :

1. Valider les cartes cochées avec `prepareWrite`, sans rien écrire sur disque à ce stade.
2. Sauvegarder l'équipe habituelle et la mettre de côté, avec la même mécanique que `switchScope` étapes (1) à (4) : snapshot, sauvegarde, coupure des PTY, retrait des cartes, relecture des files. La différence : **le périmètre ne change pas**, et ça doit marcher aussi quand le mode monorepo est désactivé. Le Loremaster et le god ne sont jamais mis de côté (`planScopeSwitch` les exclut-il déjà ? À vérifier).
   - **Confirmation** (mon choix) : la même que pour un changement de périmètre (`planScopeSwitch().busy` / `needsConfirm` / `confirmedIds`), affichée si des agents habituels sont occupés. Si l'équipe a changé entre la confirmation et l'exécution (`stale`), on relit la liste et on redemande ; on n'abandonne pas.
   - **Si la sauvegarde échoue** : on s'arrête, rien n'est lancé, l'erreur s'affiche.
   - **Si certains PTY refusent de mourir** : même traitement que pour un changement de périmètre (cartes gardées, avertissement). La mission continue.
3. Écrire l'état de mission.
4. Lancer chaque agent de mission depuis son manifeste. Il faut **extraire** la logique manifeste → spawn d'`AddAgentModal.submit` dans une fonction réutilisable (store ou module), sans changer le comportement d'AddAgentModal. Les échecs de lancement sont signalés par agent, comme dans `resumeSavedTeam`. Les ids lancés sont ajoutés à l'état de mission.

**Écart volontaire** : les manifestes de mission ne sont pas écrits dans `<home>/hires/<repoSlug>/`, pour ne pas polluer la bibliothèque de hires avec des agents jetables.

### 5. Pendant la mission

- Le bandeau affiche le besoin (tronqué) et le bouton **Terminer la mission**.
- Il est affiché dans la fenêtre de l'étage, au-dessus de la bande des agents ; le constructeur choisit l'emplacement exact dans le design Pierre & or.
- Sont bloqués (mon choix, pour protéger l'équipe mise de côté) :
  - « Composer l'équipe » ;
  - le changement de périmètre et la bascule du mode monorepo ;
  - le rappel ou l'oubli d'une équipe mémorisée.

  L'équipe mise de côté par la mission est masquée de la liste des équipes connues tant que la mission dure.
- Les worktrees des agents de mission sont **exclus de la purge automatique** (onglet Stockage) tant qu'ils ont des commits non fusionnés dans la branche de base. La purge manuelle reste possible, avec un avertissement.
- Ajouter un agent à la main reste possible. Cet agent est **considéré comme agent de mission**, donc congédié à la fin. Proposition à confirmer dans le rapport final.

### 6. Terminer la mission

1. Confirmation : « Les N agents de mission seront congédiés et l'équipe habituelle rappelée. » Elle **liste les branches de mission non intégrées** (commits absents de la branche de base) : « 2 branches non intégrées : … ». L'app ne fusionne ni ne pousse rien ; c'est l'utilisateur qui le fait (décidé par l'utilisateur).
2. Congédier les agents de mission : kill des PTY, suppression des cartes. Les files de messages restantes sont abandonnées. Les worktrees restent sur disque, protégés de la purge automatique tant que leur branche n'est pas fusionnée.
3. Rappeler l'équipe sauvegardée avec `resumeTeam`, notes d'échec comprises. Si aucune équipe n'avait été sauvegardée (étage vide au départ), il n'y a rien à rappeler.
4. Effacer l'état de mission.

Si le rappel échoue partiellement, les notes de `resumeSavedTeam` s'affichent. L'équipe sauvegardée reste mémorisée, ce qui permet de réessayer.

### 7. Redémarrage

Au chargement de l'étage, si un état de mission existe :
- le bandeau est réaffiché ;
- les agents de mission sont restaurés comme tous les agents de l'étage ;
- l'équipe habituelle reste de côté.

## Tests attendus

- `teamPrompt` :
  - sans mission, le prompt est identique ;
  - avec mission, le besoin est présent et délimité, les agents existants sont absents, le QA est obligatoire ;
  - la limite `MAX_MISSION` est respectée, et la parité TS / port Rust est vérifiée par les tests existants de parité, s'il y en a.
- `sanitize_team_input` : la mission est tronquée ou rejetée selon les caps.
- `team_store` : aller-retour de l'état de mission, valeurs invalides rejetées.
- Logique pure du lancement et de la fin de mission, testée par injection de dépendances, sur le modèle des tests de `switchScope` :
  - un échec de sauvegarde ne lance rien ;
  - les agents dont le PTY résiste restent sur l'étage ;
  - le Loremaster et le god ne sont jamais touchés ;
  - « Terminer » congédie exactement les agents de mission puis rappelle l'équipe ;
  - la purge automatique épargne un worktree de mission non fusionné ;
  - les actions bloquées pendant la mission sont bien refusées.

## Laissé au constructeur

- L'emplacement exact et le style du bandeau et du sélecteur (design Pierre & or, i18n FR/EN, vocabulaire d'Erebor : par exemple « quête » plutôt que « mission » si ça colle au ton, à proposer).
- Le stockage exact de l'état de mission (clé de `floor.json` ou fichier voisin).
- Le découpage de `switchScope` pour réutiliser sa partie « mise de côté » sans changement de périmètre.
- La forme de la fonction de spawn extraite d'AddAgentModal.
