// The company of Erebor — roster metadata only.
//
// There is no scene any more, but `Agent.character` stays in the store and in
// persisted teams, so the roster (names, default) lives on for restore/hire.
// An unknown character (from an older roster) falls back to the default.

export type CastName =
  | 'durin' | 'balin' | 'dwalin' | 'fili' | 'kili' | 'dori'
  | 'nori' | 'ori' | 'oin' | 'gloin' | 'bifur' | 'bofur'
  | 'bombur' | 'gimli' | 'thrain';

export interface CastMember {
  name: CastName;
  displayName: string;
  /** Signature accent color (hex). */
  shirt: string;
  /** Blurb shown when this character is picked / has no description yet. */
  blurb: string;
}

/** Selectable roster, in display order. */
export const CAST: CastMember[] = [
  { name: 'durin',  displayName: 'Durin',  shirt: '#5a6b8c', blurb: 'Leads the floor' },
  { name: 'balin',  displayName: 'Balin',  shirt: '#6fa8dc', blurb: 'Wise counsel' },
  { name: 'dwalin', displayName: 'Dwalin', shirt: '#9caf88', blurb: 'Stands guard' },
  { name: 'fili',   displayName: 'Fili',   shirt: '#b89b3e', blurb: 'Sharp-eyed scout' },
  { name: 'kili',   displayName: 'Kili',   shirt: '#4a7ab5', blurb: 'Quick on the draw' },
  { name: 'dori',   displayName: 'Dori',   shirt: '#8a86a6', blurb: 'Careful and steady' },
  { name: 'nori',   displayName: 'Nori',   shirt: '#7a4b6b', blurb: 'Finds what is hidden' },
  { name: 'ori',    displayName: 'Ori',    shirt: '#8c5a4b', blurb: 'Keeps the records' },
  { name: 'oin',    displayName: 'Oin',    shirt: '#b08bbf', blurb: 'Reads the signs' },
  { name: 'gloin',  displayName: 'Gloin',  shirt: '#6fae6f', blurb: 'Counts the gold' },
  { name: 'bifur',  displayName: 'Bifur',  shirt: '#d16ba5', blurb: 'Toolmaker' },
  { name: 'bofur',  displayName: 'Bofur',  shirt: '#3a3a44', blurb: 'Miner' },
  { name: 'bombur', displayName: 'Bombur', shirt: '#9a8c5a', blurb: 'Keeps everyone fed' },
  { name: 'gimli',  displayName: 'Gimli',  shirt: '#6b7a4b', blurb: 'Never backs down' },
  { name: 'thrain', displayName: 'Thrain', shirt: '#b5544a', blurb: 'Knows the old roads' },
];

export const DEFAULT_CHARACTER: CastName = 'balin';
