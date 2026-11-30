/**
 * Pure rules of a hive move (`config:changeHome`, mode 'move'). The hive's key
 * is a hash of its home, so a move gives it a new key; and the copy overwrites
 * the target's hive data, so the target must not be another hive's.
 * No Electron / fs imports — unit-tested in test/hive-move.test.cjs.
 */

/** Whether a 'move' into `target` would overwrite another (closed) hive: the
 *  folder already holds hive data, or a repo outside the moving hive is linked
 *  to it. Homes are compared normalized (`normalize`); `oldHome` is normalized. */
export function moveTargetTaken(
  target: string,
  opts: {
    oldHome: string;
    movingRepos: readonly string[];
    links: Record<string, unknown>;
    normalize: (home: string) => string;
    holdsHarnessData: boolean;
  }
): boolean {
  if (opts.holdsHarnessData) return true;
  for (const [repo, home] of Object.entries(opts.links)) {
    if (typeof home !== 'string' || !home || opts.movingRepos.includes(repo)) continue;
    const h = opts.normalize(home);
    if (h !== opts.oldHome && h === target) return true;
  }
  return false;
}

/** The context-trigger last-run map of a moved hive under its new key: per
 *  rule, the latest instant of the moved hive and of what the new key had. */
export function mergeLastRun(
  moved: Record<string, number> | undefined,
  existing: Record<string, number> | undefined
): Record<string, number> {
  const out: Record<string, number> = { ...(existing ?? {}) };
  for (const [rule, at] of Object.entries(moved ?? {})) {
    if (typeof at === 'number' && !(typeof out[rule] === 'number' && out[rule] >= at)) out[rule] = at;
  }
  return out;
}
