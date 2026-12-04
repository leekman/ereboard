/** Pure helpers of the mission ("Quest") flow. */

interface WorktreeLike {
  path: string;
  name: string;
  branch?: string | null;
  state: string;
  aheadCount: number;
  dirtyCount: number;
}

/** Worktrees whose work is not integrated: unmerged, dirty, or of unknown state. */
export function unintegrated(
  entries: readonly WorktreeLike[]
): { name: string; branch: string | null; aheadCount: number; dirtyCount: number }[] {
  return entries
    .filter((e) => e.state === 'unmerged' || e.state === 'dirty' || e.state === 'unknown')
    .map((e) => ({ name: e.name, branch: e.branch ?? null, aheadCount: e.aheadCount, dirtyCount: e.dirtyCount }));
}
