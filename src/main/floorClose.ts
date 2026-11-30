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
