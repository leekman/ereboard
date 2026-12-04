/**
 * Agent names: dwarves from Tolkien (The Hobbit, The Lord of the Rings and its
 * appendices), in their original spelling. Durin is left out: he is the
 * orchestrator's default name.
 *
 * Mirror: `DWARF_NAMES` in rust/shared-rs/src/port.rs (the team prompt the app sends).
 */
export const DWARF_NAMES = [
  'Balin', 'Dwalin', 'Fíli', 'Kíli', 'Dori', 'Nori', 'Ori', 'Óin', 'Glóin',
  'Bifur', 'Bofur', 'Bombur', 'Thorin', 'Gimli', 'Dáin', 'Thráin', 'Thrór',
  'Náin', 'Fundin', 'Gróin', 'Frár', 'Lóni', 'Náli', 'Flói', 'Narvi', 'Telchar'
] as const;

/** Rule given to the model for the `name` field of a hire. */
export const DWARF_NAME_RULE =
  `le nom d'un nain connu de Tolkien (Le Hobbit, Le Seigneur des anneaux), avec sa graphie d'origine : ${DWARF_NAMES.join(', ')}. ` +
  'Si possible, un nain dont le caractère évoque le rôle (Ori le scribe pour la documentation, Balin le sage pour la revue, Bombur pour les tâches lourdes…). ' +
  'Un nom différent par agent, jamais celui d\'un agent déjà présent, jamais Durin (réservé à l\'orchestrateur).';

/** Accent-free form, for ids and file names (Óin → oin). */
export function foldAccents(s: string): string {
  return s.normalize('NFD').replace(/[̀-ͯ]/g, '');
}

/** First dwarf name not already taken (case and accents ignored); falls back to Balin. */
export function pickDwarfName(taken: readonly string[]): string {
  const used = new Set(taken.map((n) => foldAccents(n).trim().toLowerCase()));
  return DWARF_NAMES.find((n) => !used.has(foldAccents(n).toLowerCase())) ?? 'Balin';
}
