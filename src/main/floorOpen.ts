/**
 * Where a repo opens when a floor picks it. Several hives run side by side, so
 * opening a repo never switches "the" hive: the floor joins one.
 *   - a linked repo opens in its hive, without asking;
 *   - an unlinked repo with a choice opens there (`'own'` = its own hive, as
 *     resolveRepoHarness adopts it; otherwise a hive that must still be active);
 *   - an unlinked repo with no choice and no active hive opens in its own hive;
 *   - an unlinked repo with no choice while hives are active → ask.
 * `link` = the choice must be saved in `config.repoHarnesses`.
 *
 * Pure: homes are compared as given (the caller normalizes them), and `ownHome`
 * (the resolveRepoHarness probe) is only called when the answer needs it.
 */
export type FloorOpenChoice = { hive: 'own' } | { hive: string };

export type FloorOpenDecision =
  | { kind: 'open'; home: string; link: boolean }
  | { kind: 'ask'; activeHomes: string[] };

export function decideFloorOpen(
  repo: string,
  linked: string | null,
  activeHomes: string[],
  choice: FloorOpenChoice | undefined,
  ownHome: (repo: string) => string
): FloorOpenDecision {
  if (linked) return { kind: 'open', home: linked, link: false };
  if (choice) {
    if (choice.hive === 'own') return { kind: 'open', home: ownHome(repo), link: true };
    if (activeHomes.includes(choice.hive)) return { kind: 'open', home: choice.hive, link: true };
    return { kind: 'ask', activeHomes: [...activeHomes] };
  }
  if (activeHomes.length === 0) return { kind: 'open', home: ownHome(repo), link: true };
  return { kind: 'ask', activeHomes: [...activeHomes] };
}
