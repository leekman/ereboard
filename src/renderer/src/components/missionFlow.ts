/**
 * Pure logic of the mission ("Quest") flow. No React, no window, no store —
 * loaded directly by test/mission-flow.test.cjs. Every I/O goes through the
 * injected `MissionDeps`.
 */
import type { HireManifest } from '@shared/hire';
import type { MissionState } from '@shared/mission';
import { parkCurrentTeam, planScopeSwitch, type FloorAgent, type SavedTeam, type SwitchDeps } from './scopeFlow';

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

/** Agents a mission replaces: neither god, the PO, nor the god's ephemeral
 *  workers. Parked at launch, dismissed at the end. */
export function missionWorkers<A extends FloorAgent>(agents: readonly A[]): A[] {
  return planScopeSwitch(agents).toPark;
}

export interface MissionDeps<A extends FloorAgent> extends SwitchDeps<A> {
  missionSet(s: MissionState): Promise<{ ok: boolean; error?: string }>;
  missionClear(): Promise<{ ok: boolean; error?: string }>;
  spawnHire(m: HireManifest): Promise<{ agent: A } | { error: string }>;
  /** Kills the PTY, frees the terminal, removes the card. */
  dismiss(agent: A): Promise<void>;
  /** Respawns a saved team; returns the notes of `resumeTeam`. */
  resume(team: SavedTeam): Promise<string[]>;
  /** Current date, ISO. */
  now(): string;
}

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

export type StartMissionResult<A> =
  | { ok: true; launched: A[]; failures: string[]; notParked: string[]; mission: MissionState }
  | { ok: false; error: string; stale?: true };

/**
 * Launch a mission: park the usual team (exactly `confirmedIds`), record the
 * mission, then spawn its agents concurrently. If the mission cannot be
 * recorded, the parked team is recalled and nothing is launched. A spawn
 * failure is reported per agent; the mission stays active.
 */
export async function startMission<A extends FloorAgent>(
  deps: MissionDeps<A>,
  input: { need: string; manifests: HireManifest[]; scope: string[]; summary: string; confirmedIds: readonly string[] }
): Promise<StartMissionResult<A>> {
  const scope = [...input.scope].sort();
  const park = await parkCurrentTeam(deps, scope, input.summary, input.confirmedIds);
  if (!park.ok) return park;
  const { savedId, notParked, notParkedIds } = park;

  let set: { ok: boolean; error?: string };
  const mission: MissionState = {
    need: input.need, parkedTeamId: savedId ?? undefined, startedAt: deps.now(),
    // Usual-team agents whose PTY resisted stay on the floor: never dismissed at the end.
    ...(notParkedIds.length > 0 ? { keptIds: notParkedIds } : {})
  };
  try {
    set = await deps.missionSet(mission);
  } catch (e) {
    set = { ok: false, error: errText(e) };
  }
  if (!set.ok) {
    if (savedId) {
      try {
        const team = (await deps.teamsList(scope)).find((t) => t.id === savedId);
        if (team) await deps.resume(team);
      } catch { /* the mission error is what the user must see */ }
    }
    return { ok: false, error: set.error ?? 'mission not saved' };
  }

  const launched: A[] = [];
  const failures: string[] = [];
  const results = await Promise.all(input.manifests.map(async (m) => {
    try {
      return await deps.spawnHire(m);
    } catch (e) {
      return { error: errText(e) };
    }
  }));
  results.forEach((r, i) => {
    if ('agent' in r) launched.push(r.agent);
    else failures.push(`${input.manifests[i].name}: ${r.error}`);
  });
  return { ok: true, launched, failures, notParked, mission };
}

/** Agents `endMission` dismisses: the mission workers minus the usual-team
 *  agents kept on the floor at launch (`keptIds`). */
export function agentsToDismiss<A extends FloorAgent>(agents: readonly A[], mission: MissionState): A[] {
  const kept = new Set(mission.keptIds ?? []);
  return missionWorkers(agents).filter((w) => !kept.has(w.id));
}

/**
 * End a mission: dismiss its workers (except `keptIds`; one failure does not
 * stop the others), clear the mission record, and only then recall the usual
 * team. If the record cannot be cleared nothing is recalled (`cleared: false`),
 * so a retry never dismisses the recalled company. Returns the notes to show.
 */
export async function endMission<A extends FloorAgent>(
  deps: MissionDeps<A>,
  mission: MissionState,
  scope: string[]
): Promise<{ notes: string[]; cleared: boolean }> {
  const notes: string[] = [];
  for (const a of agentsToDismiss(deps.agents(), mission)) {
    try {
      await deps.dismiss(a);
    } catch (e) {
      notes.push(`${a.name}: ${errText(e)}`);
    }
  }

  try {
    const cleared = await deps.missionClear();
    if (!cleared.ok) {
      notes.push(`The quest could not be closed: ${cleared.error ?? 'unknown error'}`);
      return { notes, cleared: false };
    }
  } catch (e) {
    notes.push(`The quest could not be closed: ${errText(e)}`);
    return { notes, cleared: false };
  }

  if (mission.parkedTeamId) {
    try {
      const team = (await deps.teamsList([...scope].sort())).find((t) => t.id === mission.parkedTeamId);
      if (team) notes.push(...await deps.resume(team));
      else notes.push('The usual company could not be found; it was not recalled.');
    } catch (e) {
      notes.push(`The usual company could not be recalled: ${errText(e)}`);
    }
  }
  return { notes, cleared: true };
}

/** Message when a mission blocks a floor change (scope switch, team resume), else null. */
export function missionBlocks(mission: MissionState | null): string | null {
  return mission ? 'A quest is under way — finish it first.' : null;
}

/** Known teams to offer: the usual team parked by the mission is hidden. */
export function visibleKnownTeams(teams: readonly SavedTeam[], mission: MissionState | null): SavedTeam[] {
  const parked = mission?.parkedTeamId;
  return parked ? teams.filter((t) => t.id !== parked) : [...teams];
}
