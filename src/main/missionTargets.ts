/** Pure helpers for scheduled missions / context triggers across several hives. */

export interface MissionRuntimeView {
  key: string;
  godId: string | null;
  agentIds: string[];
}

/** Who a mission reaches: an empty / 'god' / 'human' recipient is the orchestrator of each
 *  runtime that has one; any other id reaches each runtime that has that agent. */
export function missionTargets(to: string, runtimes: MissionRuntimeView[]): { key: string; agentId: string }[] {
  const out: { key: string; agentId: string }[] = [];
  const toGod = !to || to === 'god' || to === 'human';
  for (const rt of runtimes) {
    if (toGod) {
      if (rt.godId) out.push({ key: rt.key, agentId: rt.godId });
    } else if (rt.agentIds.includes(to)) {
      out.push({ key: rt.key, agentId: to });
    }
  }
  return out;
}

/** Migration of the legacy global `triggers.context.lastRun` kv value to the per-hive key.
 *  Copied under the configured hive's key (never over an existing value), then deleted.
 *  Without a configured hive nothing is touched. */
export function planLastRunMigration(input: {
  legacy: Record<string, number> | undefined;
  homeKey: string | null;
  existing: Record<string, number> | undefined;
}): { copyTo: Record<string, number> | null; deleteLegacy: boolean } {
  if (!input.legacy || !input.homeKey) return { copyTo: null, deleteLegacy: false };
  return { copyTo: input.existing ? null : input.legacy, deleteLegacy: true };
}
