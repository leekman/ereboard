# Écarts connus du portage (à vérifier en recette)

## Fenêtres et onglets (main_process, 1/2)
- Fermeture d'étage : Tauri ne lance pas `beforeunload` sur une webview enfant → `beforeunload` synthétique (eval) + attente de 500 ms (`UNLOAD_GRACE_MS`) au lieu d'une attente réelle plafonnée à 2 s. Le vidage du roster n'est pas garanti.
- Pas d'équivalent de `wc.once('destroyed')` pour une webview détruite seule (la fenêtre détruite est couverte).
- Confirmations de fermeture : dialogues bloquants hors du thread principal ; le close est toujours empêché, puis relancé une fois les étages déchargés.
- Déplacement d'onglet : `Webview::reparent`, sans rechargement de la page.
- Partition par étage : `profile_identifier` (macOS) / `data_directory` ; la numérotation repart à 1 à chaque lancement.
- Quit : Cmd-Q = item de menu à nous ; `window-all-closed` → `ExitRequested{code: None}` ; `activate` → `RunEvent::Reopen`.
- Fenêtre : titre Overlay + `hidden_title` sur macOS ; hôte invisible jusqu'au premier chargement.
- **Non portés** : instance unique (à faire : `tauri-plugin-single-instance`), refus du micro, `registerAccelerator:false`, DevTools seulement en debug ; zoom via `set_zoom(1.2^niveau)`.
- `CancelToken` sans identité → numéro de run ; la migration du roster tourne en bloquant.

## Modules feuilles
- pty : sur une sortie normale, le signal vaut 0 sous Unix (comme node-pty) ; une ligne cmd.exe pré-échappée devient `/d /s /c` en argv (Windows non vérifié).
- hidden_claude : un binaire introuvable donne `{ok:false}` dès le spawn.
- reflect : le timer repart après la fin d'un passage (au lieu de `setInterval`).
- hooks : une connexion = une trame ; une trame qui n'est pas un objet = payload vide ; suppression explicite du socket.
- hive : ordre des clés de `registry.json` = ordre de la struct ; `HiveMessage` typé ; lanceur `hive-node` via `set_node_exec_path`.
- config : lecture tolérante champ par champ ; patch `null` = champ retiré.
- Code Windows (pipes nommés, cmd.exe) non compilé ici.

## Logique partagée
- 21 cas hors type TS en known-diffs (ADR-012).
