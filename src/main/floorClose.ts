/**
 * The confirmation shown when a floor (window) closes, kept pure for tests.
 * A floor close stops its own terminals; when it is the LAST floor of its hive
 * it also stops the hive (orchestrator and agents). No terminal at stake → no
 * dialog.
 */
export function floorCloseWarning(opts: {
  /** Terminals this floor owns (killed by the close). */
  owned: number;
  /** This floor is the only one left in its hive. */
  lastOfHive: boolean;
  /** Live PTYs of the hive (god included). */
  hiveLive: number;
}): { message: string; detail: string } | null {
  const { owned, lastOfHive, hiveLive } = opts;
  if (lastOfHive && hiveLive > 0) {
    return {
      message: `Close this floor? It is the last floor of its hive: ${hiveLive} running terminal${hiveLive === 1 ? '' : 's'} will be stopped.`,
      detail: "The hive's orchestrator and agents will stop."
    };
  }
  if (owned > 0) {
    return {
      message: `Close this floor? ${owned} running terminal${owned === 1 ? '' : 's'} on it will be stopped.`,
      detail: 'Other floors keep running.'
    };
  }
  return null;
}

/**
 * The aggregated confirmation shown when a host window with several floor tabs
 * closes. Every floor's own terminals stop, and each hive with no floor left
 * outside this host stops too. No terminal at stake → no dialog.
 */
export function hostCloseWarning(input: {
  /** Floors (tabs) of the host. */
  floors: { owned: number; hiveKey: string | null }[];
  /** Floors of this hive OUTSIDE the host. */
  hiveFloorsElsewhere: (hiveKey: string) => number;
  /** Live PTYs of the hive (god included). */
  hiveLive: (hiveKey: string) => number;
}): { message: string; detail: string } | null {
  const { floors, hiveFloorsElsewhere, hiveLive } = input;
  const owned = floors.reduce((n, f) => n + f.owned, 0);
  const stopping = new Set<string>();
  for (const f of floors) {
    if (f.hiveKey !== null && hiveFloorsElsewhere(f.hiveKey) === 0) stopping.add(f.hiveKey);
  }
  let hiveTerminals = 0;
  for (const key of stopping) hiveTerminals += hiveLive(key);
  if (owned === 0 && hiveTerminals === 0) return null;
  const plural = (n: number, word: string): string => `${n} ${word}${n === 1 ? '' : 's'}`;
  // Only hive terminals at stake: no « 0 running terminals » clause.
  let message = owned > 0
    ? `Close this window? ${plural(floors.length, 'floor')} in this window: ${plural(owned, 'running terminal')} on them will be stopped.`
    : `Close this window? ${plural(floors.length, 'floor')} in this window.`;
  let detail = 'Other windows keep running.';
  if (stopping.size > 0) {
    message += ` ${plural(stopping.size, 'hive')} will stop (${plural(hiveTerminals, 'running terminal')}).`;
    detail = "The stopped hives' orchestrators and agents will stop. Other windows keep running.";
  }
  return { message, detail };
}
