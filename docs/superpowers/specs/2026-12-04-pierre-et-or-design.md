# Design system « Pierre & or » et logo recentré

Date : 2026-12-04 · Auteur : Valentin Estreguil (avec Claude)

## Intention

1. **Logo** : à l'installation (fenêtre du DMG, Dock), l'icône paraît décentrée et « fait moche ».
2. **Design system** : l'UI actuelle (gris neutres shadcn/Orca, Geist, accents néon) est jugée **froide**, et à part le nom on dirait encore Munder Difflin. On veut qu'elle colle au thème de l'app (Erebor, forge naine : Durin, Balin…, logo enclume) **tout en restant pro**.

Maquettes : canevas https://claude.ai/artifact/23WnbW7ysrAXALc1ionpc1. L'utilisateur a choisi la piste **B · Pierre & or**.

## Objectifs

- Icône d'app où le dessin est visuellement centré et qui respecte la marge des icônes macOS.
- Palette chaude pierre + or patiné en sombre (défaut), et un thème clair assorti.
- Titres et noms d'agents en serif (Fraunces), titres de section en petites capitales espacées sous un double filet.
- Rayons plus secs (3-4 px).

## Non-objectifs

- Retour au pixel art dans l'UI, ni décor de jeu (bordures en pierre, textures, runes).
- Refonte de la mise en page ou des composants : on change l'habillage, pas la structure.
- Nouveau logo : on garde l'enclume en pixel art, on la recadre.

## Anti-objectifs

- Une UI « médiévale fantasy » kitsch : ça doit rester un outil de dev sérieux.
- Perdre en lisibilité : textes à 4,5:1 minimum, statuts toujours distinguables (pas seulement par la teinte).
- Dépendre du réseau pour les polices : Fraunces est embarquée comme Geist (cf. `fonts.css`).

## Approches considérées

- **A · Braise** : charbon chaud et accent orange, Geist conservée. Risque minimal, mais ça reste peu marqué.
- **B · Pierre & or** (retenue) : pierre chaude, or, serif pour les titres. C'est la piste la plus proche du thème, qui reste sobre et s'accorde avec le logo.
- **C · Arkenstone** : bleu nuit et coins taillés. Plus singulière, mais froide, ce qui va à l'encontre de la demande, et elle jure avec le logo chaud.

## Décisions

### Logo (choix de Claude)

- Dans `tools/make-logo.cjs`, l'axe du marteau et le pied de l'enclume (aujourd'hui centrés à ~x=592 sur 1024) passent au centre de la tuile. On décale le sprite et on raccourcit la bigorne si elle déborde. Les étincelles sont rééquilibrées de part et d'autre.
- L'icône macOS (`.icns`) applique la grille macOS : tuile 824/1024 centrée, marge transparente, cellules de 32 px entières. Windows et Linux restent pleine page, comme ces plateformes l'attendent (ajusté après relecture ; l'idée « marge partout » rapetissait l'icône dans la barre des tâches). Le `logo.png` interne reste sans tuile.

### Palette sombre (défaut), en reprenant les noms de tokens existants

| Rôle | Valeur |
|---|---|
| Fond app / terminal (`cream-50/100`) | `#191816` (le terminal garde le fond de l’app, choix de mise en œuvre pour éviter une couture autour du terminal) |
| Colonne, cartes (`paper-100`) | `#1f1d1a`, carte `#25231f` |
| Surface sourde / sélection (`cream-200`, `paper-200`) | `#2e2b26` |
| Bordure (`ink-300`) / séparateur (`ink-100`) | `#433e35` / `#2e2b26` |
| Texte 900 / 700 / 500 | `#eee8dc` / `#b8af9d` / `#968d7b` |
| Accent principal (or) | `#cfa94e`, nouveau token `--cth-accent` (+ `--cth-accent-soft` ≈ 13 %) |
| Accent secondaire (mithril) | `#aab4bf` |
| Statuts | working `#cfa94e`, thinking `#9fb3c6`, waiting `#e0874a`, idle `#968d7b`, success `#8fbf86`, blocked rouge brique à définir |
| Monogramme | fond `#2e2a22` |

Les six accents d'agent (coral, mint…) sont désaturés pour s'accorder à la pierre, mais restent distinguables entre eux.

### Thème clair (choix de Claude)

Parchemin et pierre claire : fond environ `#f6f2ea`, encre `#24211c`, or foncé autour de `#8a6a1f` pour garder 4,5:1 sur le texte. Les valeurs exactes sont laissées au constructeur, sous la contrainte de contraste.

### Typographie

- Nouveau token `--cth-font-title` : Fraunces (variable, sous-ensemble latin, embarquée dans `assets/fonts`). Il s'applique aux noms d'agents, aux titres de panneaux et de modales, et au nom d'app dans la barre de titre.
- `--cth-font-display` reste Geist. Ses 66 usages (boutons, libellés) **ne passent pas** en serif (choix de Claude : une serif sur chaque bouton ferait « fantasy »).
- Titres de section (« La compagnie »…) : 11 px, petites capitales, `letter-spacing .14em`, couleur `ink-500`, double filet de 3 px dessous. On ajoute un utilitaire CSS ou des tokens pour ce motif.

### Formes

- Rayons : `sm` 3 px, `md` 4 px, `lg` 6 px.
- Sélection d'une carte : liseré intérieur or de 1 px.
- Boutons primaires : fond or, texte sombre.

### Terminal

La palette xterm (`PtyTerminalView`) suit le fond pierre et l'or pour le curseur et la sélection.

## Contraintes

- `tokens.css` et `tokens.ts` évoluent ensemble.
- `test/css-vars-defined.test.cjs` doit rester vert, ainsi que `npm run typecheck` et les tests.
- Node 22 pour les commandes npm.

## Laissé au constructeur

- Les valeurs exactes du thème clair et des accents d'agent désaturés, sous les contraintes de contraste.
- La liste précise des composants qui reçoivent `--cth-font-title` : le principe est « titres et noms, pas les contrôles ».
- Le décalage exact du sprite du logo, tant que le résultat est centré à l'œil.
