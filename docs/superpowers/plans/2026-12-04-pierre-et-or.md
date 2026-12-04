# Pierre & or + logo recentré — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Recentrer l'icône d'app avec la marge macOS et passer l'UI au design system « Pierre & or ».

**Architecture:** L'icône est générée par `tools/make-logo.cjs` (sprite 24×24 → svg/png/ico/icns), puis `tauri icon` produit `rust/app/icons`. L'UI est entièrement pilotée par les tokens `--cth-*` (`tokens.css`, miroir `tokens.ts`). Le thème sombre est un bloc d'override. Les couleurs codées en dur hors tokens se trouvent dans la splash (`index.html`), la barre d'onglets (`tabs/tabs.css`), Monaco (`ide/monaco.ts`), xterm (`PtyTerminalView.tsx`) et le fond de fenêtre Rust (`host_window.rs`).

**Tech Stack:** React + TS (Vite), Tauri 2 / Rust, node:test.

**Spec:** `docs/superpowers/specs/2026-12-04-pierre-et-or-design.md`

## Global Constraints

- Node 22 (`source ~/.nvm/nvm.sh && nvm use 22`) pour toute commande npm.
- `tokens.css` et `tokens.ts` changent ensemble.
- Contraste du texte ≥ 4,5:1 sur son fond, dans les deux thèmes.
- Polices embarquées, aucun chargement réseau. Fraunces est sous OFL : licence ajoutée dans `assets/fonts` et `ATTRIBUTION.md`.
- Valeurs sombres : celles du tableau de la spec, à reprendre telles quelles.

## Review Focus

- Thème clair : une page entière ouverte en clair (modales, kanban) garde un texte lisible et un or foncé lisible.
- Accents d'agent : les six couleurs, une fois désaturées, restent distinguables entre elles sur la tuile monogramme.
- Démarrage : la splash, la barre d'onglets et le fond de fenêtre natif ont la même couleur, sans flash gris neutre.
- Texte en Fraunces avec des caractères accentués (Óin, Glóin) : pas de bascule vers une police de secours.
- Icône : rendu net en 16 et 32 px (`.ico`, menus) malgré la marge ajoutée.

---

### Task 1 : Logo centré + marge macOS

**Files:** Modify `tools/make-logo.cjs`. Régénérés : `build/icon.{svg,png,ico,icns}`, `src/renderer/src/assets/brand/logo.png`, `rust/app/icons/*`.

- [ ] Décaler le sprite de 2 colonnes vers la gauche, de sorte que l'axe du marteau (cols 12-13) et le pied de l'enclume soient centrés sur la grille 24. Raccourcir la bigorne pour qu'elle reste dans la grille, et rééquilibrer les étincelles en symétrie gauche/droite.
- [ ] Tuile d'app à environ 824/1024, centrée, avec une marge transparente (grille macOS) : `layout()` prend une échelle de tuile, `R_SPRITE` reste relatif à la tuile. Le `logo.png` sans tuile n'est pas concerné.
- [ ] Vérification : dans le svg généré, centre des rects du marteau ≈ 512 ± 20. Lancer `node tools/make-logo.cjs`, puis `npx tauri icon build/icon.png -o rust/app/icons` et regarder `build/icon.png`.
- [ ] Commit `fix(logo): icône recentrée et marge macOS`.

### Task 2 : Tokens Pierre & or (sombre + clair) et police de titre

**Files:** Modify `src/renderer/src/design/tokens.css`, `tokens.ts`, `fonts.css`, `assets/ATTRIBUTION.md`. Create `assets/fonts/fraunces-latin-var.woff2` et sa licence. Test : `test/css-vars-defined.test.cjs` (existant).

**Produces:** `--cth-accent`, `--cth-accent-soft`, `--cth-on-accent`, `--cth-accent-2`, `--cth-font-title`, `--cth-section-rule` (`3px double var(--cth-ink-300)`), `--cth-section-ls` (`.14em`).

- [ ] Mettre les valeurs sombres de la spec dans le bloc `[data-cth-theme='dark']`. Statut `blocked` : `#d9534a`. Monogramme : `#2e2a22`. Ajouter les `-light` des accents.
- [ ] Bloc clair `:root` en parchemin : ground `#f6f2ea`, paper `#efe9dd`, ink-900 `#24211c`, accent `#8a6a1f`. Toute couleur de texte doit tenir 4,5:1.
- [ ] Désaturer les accents d'agent (coral, mint, sky, lemon, lilac, peach) sur une même plage de luminosité, en gardant des écarts de clarté entre eux.
- [ ] Rayons : sm 3, md 4, lg 6.
- [ ] Déclarer Fraunces en variable via `@font-face` dans `fonts.css`. Ajouter `--cth-font-title: "Fraunces", Georgia, serif` et le miroir `type.title` dans `tokens.ts`.
- [ ] Lancer `npm run test:focused` (vert) puis `npm run typecheck`. Commit `feat(design): tokens Pierre & or`.

### Task 3 : Couleurs codées en dur hors tokens

**Files:** `src/renderer/index.html` (splash), `src/renderer/src/tabs/tabs.css`, `src/renderer/src/ide/monaco.ts`, `src/renderer/src/components/PtyTerminalView.tsx` (THEMES light/dark), `rust/app/src/main_process/host_window.rs` (`BACKGROUND`).

- [ ] Réaligner chaque fichier sur la palette. Sombre : ground `#191816` ; terminal et Monaco `#121110` ; texte `#eee8dc` ; sélection `#433e35` ; curseur or `#cfa94e`. Clair : les équivalents parchemin. `BACKGROUND` passe à `Color(25, 24, 22, 255)` et son commentaire est mis à jour. L'onglet actif de `tabs.css` prend le liseré or du haut, comme sur la maquette.
- [ ] Vérifier qu'aucun résidu de l'ancienne palette ne subsiste : `grep -rn "#0a0a0a\|#171717\|#fafafa" src/renderer rust/app/src` ne doit plus rien sortir de pertinent. Lancer `cargo check -p ereboard-app` (ou le nom du crate de l'app).
- [ ] Commit `feat(design): splash, onglets, terminal et éditeur en Pierre & or`.

### Task 4 : Typo de titre, titres de section, accent or dans les composants

**Files:** `AgentCard.tsx`, `AgentDetailPanel.tsx`, `AgentMonogram.tsx`, `AgentStrip.tsx`, les en-têtes de modales (`PixelPanel.tsx` ou équivalent), la barre de titre (`App.tsx`), le bouton primaire (`PixelButton.tsx`).

- [ ] Appliquer `--cth-font-title` aux noms d'agents (carte, en-tête de détail), aux titres de panneaux et de modales et au nom d'app. Pas aux boutons, aux libellés ni aux champs.
- [ ] Faire passer les titres de section de la colonne et des réglages au motif « 11 px, majuscules, `--cth-section-ls`, `ink-500`, filet `--cth-section-rule` ».
- [ ] Carte sélectionnée : liseré intérieur `--cth-accent`. Bouton primaire : fond `--cth-accent`, texte `--cth-on-accent`.
- [ ] Lancer `npm run typecheck` et `npm run test:focused`, puis `npm run build:web`. Commit `feat(design): titres en Fraunces, sections gravées, accent or`.

### Task 5 : Doc

- [ ] Mettre à jour l'en-tête de `DESIGN.md` : l'UI suit désormais la spec Pierre & or. Commit de la spec, du plan et de la doc.
