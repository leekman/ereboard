# Onglets d'étages — design (MVP)

Date : 2026-12-01. Statut : approuvé comme MVP (« on peut faire un mvp simple et changer après »).

## Intention

Depuis `feat/hives-paralleles`, on peut ouvrir plusieurs repos (étages) en même temps, chacun dans son hive. Mais chaque étage est une fenêtre : plusieurs repos en parallèle signifient un empilement de fenêtres. L'utilisateur veut ranger ses étages en **onglets dans une même fenêtre**, pouvoir **détacher** un onglet en fenêtre, et **choisir onglet ou fenêtre** quand il ouvre un nouvel étage. Seule information voulue sur un onglet en arrière-plan : une **pastille avec le nombre de « ask me » en attente**.

Les onglets natifs macOS (`tabbingIdentifier`) ont été essayés et rejetés : rendu jugé laid avec l'en-tête `hiddenInset`. On dessine donc notre propre barre.

## Objectifs

- Une fenêtre hôte peut contenir N étages, un seul visible à la fois ; changer d'onglet ne recharge rien, les étages cachés continuent de tourner (terminaux, polls, hive).
- Barre d'onglets dessinée par l'app, en haut de la fenêtre, à droite des feux macOS, thème sombre (`#0a0a0a`) : nom du repo, pastille numérique si des « ask me » attendent, croix de fermeture, bouton « + ».
- La barre n'apparaît que si la fenêtre a **au moins 2 onglets** : une fenêtre à un seul étage est identique à aujourd'hui.
- Ouvrir : ⌘T → nouvel onglet dans la fenêtre active ; ⌘⇧N → nouvelle fenêtre (comportement actuel) ; « + » → nouvel onglet. Les deux mènent à l'écran habituel de choix du repo.
- Détacher : glisser un onglet hors de la barre, ou clic droit → « Détacher dans une nouvelle fenêtre ». Sans rechargement de l'étage.
- Rattacher : clic droit → « Déplacer vers la fenêtre… » (sous-menu listant les autres fenêtres hôtes). Sans rechargement.
- Fermer : ⌘W ou la croix ferme l'onglet actif / visé, avec la même confirmation qu'aujourd'hui pour la fermeture d'un étage (terminaux vivants ; dernier étage d'un hive). Fermer la fenêtre ferme tous ses onglets (une seule confirmation agrégée).
- Relance : les étages reviennent **groupés comme avant** (mêmes fenêtres, même ordre, onglet actif).

## Non-objectifs (MVP)

- Réordonner les onglets par glisser.
- Glisser un onglet d'une fenêtre à une autre (le menu contextuel suffit).
- Windows / Linux : le code ne doit pas les casser, mais ils ne sont pas testés.
- Autre signal d'activité que la pastille « ask me » (pas d'indicateur « agent qui travaille »).
- Mémoriser la géométrie de chaque fenêtre hôte au-delà de ce qui existe (la fenêtre primaire garde `window.bounds`).

## Anti-objectifs

- **Aucun rechargement d'étage** lors d'un changement d'onglet, d'un détachement ou d'un déplacement : un étage rechargé perd l'état xterm affiché et relance ses polls ; c'est l'échec à éviter.
- **Pas de régression multi-hive** : l'identité d'un étage reste son `webContents.id` ; routage des événements, PTY, hive par étage, `FloorRegistry` inchangés.
- Une fenêtre à un seul étage ne doit visuellement pas changer.
- Fermer un onglet ne doit jamais fermer ou arrêter un autre onglet (sauf la logique existante « dernier étage d'un hive → le hive s'arrête »).

## Contraintes

- Electron 32.3.3 : `BaseWindow` + `WebContentsView` disponibles ; un `WebContentsView` peut être retiré d'une fenêtre et ajouté à une autre sans recharger sa page.
- Tout le processus principal raisonne par `webContents` d'étage (`evt.sender`, `FloorRegistry` keyed by `webContents.id`, `ptyManager.killByOwner(wc)`, partition `persist:floor-N` par étage). On garde cette unité.
- Le code utilise `BrowserWindow.fromWebContents(evt.sender)` (≈7 sites : dialogues, titre, `floor:release`…) et `mainWindow` (≈24 usages) ; ces appels supposent « une page = une fenêtre ».
- Node 22 (nvm) pour dev/tests.

## Approches considérées

1. **Onglets natifs macOS** (`tabbingIdentifier`, `addTabbedWindow`) — quasi gratuit, détachement natif. **Rejeté** après essai : rendu laid avec l'en-tête maison.
2. **Fenêtre hôte + un `WebContentsView` par étage + barre maison** — contrôle total de l'apparence, pastille, détachement sans rechargement en déplaçant la vue. Coût : tout ce qui dépend de la fenêtre est à adapter. **Retenu.**
3. **Plusieurs étages dans une seule page React** — écarté : le renderer suppose un étage par page (lecture synchrone du roster au chargement, stockage isolé par partition) ; réécriture massive.

## Design retenu

### Fenêtre hôte

- Une **fenêtre hôte** (`BaseWindow`, `titleBarStyle: 'hiddenInset'`, fond `#0a0a0a`) contient :
  - une **vue barre d'onglets** (`WebContentsView`, petite page dédiée, hauteur fixe ~36 px, présente seulement à ≥ 2 onglets) ;
  - un **`WebContentsView` par étage**, tous empilés dans la zone sous la barre ; seul l'onglet actif est visible (les autres `setVisible(false)`), tous restent vivants et non throttlés (`backgroundThrottling: false`, déjà le cas).
- À 1 onglet, l'étage occupe toute la fenêtre (y compris la zone des feux, comme aujourd'hui).
- Les `webPreferences` d'un étage sont exactement celles d'aujourd'hui (preload, sandbox, contextIsolation, partition `persist:floor-N` pour les étages, session par défaut pour le primaire).

### Modèle (processus principal)

- Un module `tabs` (nouveau) tient : fenêtres hôtes → liste ordonnée d'étages (`webContents.id`) + étage actif ; et l'inverse étage → fenêtre hôte.
- Helper unique `hostWindowOf(wc)` qui remplace `BrowserWindow.fromWebContents(evt.sender)` partout (dialogues ancrés à la fenêtre hôte, focus…). Le titre de fenêtre = titre de l'étage actif.
- `mainWindow` : à revoir pour désigner l'étage actif de la fenêtre hôte focalisée (ou la fenêtre hôte, selon l'usage de chaque site).
- La création d'un étage (`createWindow` aujourd'hui) devient « créer une vue d'étage et l'ajouter à une fenêtre hôte (existante ou nouvelle) » ; tout le câblage par étage existant (bind du repo avant chargement, attache au hive, `setWindowOpenHandler`, PTY owner, fermeture) est conservé, rattaché à la vue au lieu de la fenêtre.

### Barre d'onglets

- Page renderer séparée (2e entrée HTML), minimale ; parle au processus principal par un petit IPC dédié : état (onglets, actif, pastilles), actions (activer, fermer, nouvel onglet, détacher, déplacer vers, menu contextuel natif via `Menu.popup`).
- **Pastille** : chaque étage connaît déjà son nombre de questions ouvertes (`useOpenQuestionCount`) ; il le pousse au processus principal (`floor:askCount`, à chaque changement) qui le relaie à la barre de sa fenêtre hôte. Deux onglets du même hive affichent le même nombre (les « ask me » appartiennent au hive) — accepté.
- Libellé : basename du repo (comme `floorTitle`), « Nouvel étage » tant qu'aucun repo n'est choisi.
- Détacher par glisser : un glisser qui sort de la barre (pointeur relâché hors des bornes de la vue barre) déclenche « détacher » ; la nouvelle fenêtre s'ouvre près du point de relâchement.

### Ouverture, fermeture, détachement

- ⌘T : nouvel onglet dans la fenêtre hôte focalisée (s'il n'y en a pas, nouvelle fenêtre). ⌘⇧N : nouvelle fenêtre hôte. Entrées de menu correspondantes dans « File ». Restent soumises au réglage `multiWindow` comme aujourd'hui.
- Fermer un onglet = la logique actuelle de fermeture d'un étage (confirmation de ses terminaux, avertissement « dernier étage d'un hive », détache du hive, `openFloors`), puis retrait de la vue ; si c'était le dernier onglet, la fenêtre hôte se ferme.
- Fermer une fenêtre hôte : une confirmation agrégée sur les étages qu'elle contient, puis fermeture de chacun.
- Détacher / déplacer : retirer la vue de l'hôte A, l'ajouter à l'hôte B (nouvelle ou existante), recalculer les bornes ; aucun rechargement, aucun changement de `webContents.id`, donc aucun impact hive/PTY.
- Fermeture de l'app / closing time : inchangé dans son principe, mais itère sur les étages (vues), plus sur les fenêtres.

### Persistance

- `openFloors` (liste de repos) devient une disposition : liste de fenêtres, chacune avec la liste ordonnée de ses repos et l'index actif. Lecture tolérante de l'ancien format (liste plate → une fenêtre par repo, comportement actuel).

## Arbitrages (décidés à la rédaction, à contester si besoin)

- **Étage primaire** : « primaire » reste une propriété de l'étage (session par défaut, sink PTY par défaut), pas d'une fenêtre. Il peut être détaché/déplacé comme les autres. `window.bounds` est la géométrie de la **fenêtre hôte qui contient l'étage primaire** ; les autres hôtes cascadent comme les étages aujourd'hui. À la relance, la fenêtre hôte du primaire est restaurée en premier, avec ces bornes.
- **Réglage `multiWindow`** : les onglets suivent le même réglage. Désactivé = comportement actuel (une fenêtre, pas de menu, ni ⌘T ni ⌘⇧N). Activé = menu installé, ⌘T / ⌘⇧N / « + » disponibles.
- **Onglet « Nouvel étage »** : c'est une vue d'étage normale (partition propre) affichant l'écran actuel de choix du repo, sans hive tant qu'aucun repo n'est choisi. Le fermer retire simplement l'onglet. ⌘T sur une fenêtre à un onglet fait apparaître la barre (2 onglets) et redimensionne l'étage existant sous la barre.
- **Glisser pour détacher** : détache seulement si le pointeur est relâché **hors de la fenêtre hôte** ; un relâchement dans la fenêtre (barre ou contenu) annule.
- **Pastille** : affichée sur **tous** les onglets, actif compris, dès que le nombre est > 0.
- **Confirmations** :
  - fermer un onglet (croix, ⌘W) → le dialogue natif actuel de fermeture d'un étage (ses terminaux, avertissement « dernier étage d'un hive »), piloté par le processus principal, pas par `beforeunload` ;
  - fermer une fenêtre hôte → **un seul** dialogue agrégé qui remplace les dialogues par étage et reprend leurs informations (terminaux vivants, hives qui s'arrêteront) ;
  - quitter l'app (⌘Q, dernière fenêtre hors macOS) → chemin de sortie actuel inchangé (`teardownAndQuit`, closing time), appliqué à tous les étages.
- **Raccourcis** : ⌘T, ⌘W, ⌘⇧N passent par les accélérateurs du menu d'application, donc fonctionnent quel que soit le focus (étage ou barre). ⌘W ferme l'onglet actif (ou la fenêtre si elle n'a qu'un onglet).

## Laissé au constructeur

- Détail du découpage en modules et du nom des IPC.
- Rendu exact de la barre (typo, couleurs de la pastille) dans le style sombre existant.
- Hauteur exacte de la barre et marge à gauche pour les feux.
- Stratégie pour chacun des usages de `mainWindow` (vue active vs fenêtre hôte), à condition qu'aucun comportement actuel ne change pour une fenêtre à un seul étage.
- Raccourcis bonus (⌘1…9, ⌘⇧[ / ⌘⇧]) : facultatifs.
