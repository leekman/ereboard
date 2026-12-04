/**
 * Mission ("Quest") actions wired to the store and the preload API: load the
 * recorded mission, launch one (via the pure `startMission`) and end it.
 */
import type { HireManifest } from '@shared/hire';
import { useStore, floorRepo, type Agent } from './store';
import type { HarnessConfig } from './config';
import { parkEntries } from './parking';
import { spawnHire } from './spawnHire';
import { resumeTeamUnguarded } from './scopeActions';
import { disposeTerminal } from '@/components/terminalPool';
import { endMission, missionBlocks, startMission, type MissionDeps } from '@/components/missionFlow';
import { knownTeamsScope, ptyAlreadyGone, type SavedTeam } from '@/components/scopeFlow';

/** Read the recorded mission into the store (banner state, resume guard). */
export async function loadMission(): Promise<void> {
  try {
    useStore.getState().setMission(await window.cth.missionGet());
  } catch (e) {
    console.warn('[mission] load failed', e);
  }
}

function missionDeps(config: HarnessConfig, scope: string[]): MissionDeps<Agent> {
  const st = useStore.getState();
  const currentTeamId = st.currentTeamId ?? undefined;
  return {
    agents: () => useStore.getState().agents,
    queues: () => useStore.getState().messageQueues,
    slim: (list) => parkEntries(list, {}, list.map((a) => a.id)).parked,
    parkPty: (ptyId) => window.cth.parkPty(ptyId),
    parkAgents: (ids) => useStore.getState().parkAgents(ids),
    teamsSave: (t) => window.cth.teamsSave(t),
    teamsForget: (s, id) => window.cth.teamsForget(s, id),
    scopeSet: (s) => window.cth.scopeSet(s),
    teamsList: (s) => window.cth.teamsList(s),
    currentTeamId,
    currentTeam: currentTeamId ? st.knownTeams.find((t) => t.id === currentTeamId) : undefined,
    missionSet: (m) => window.cth.missionSet(m),
    missionClear: () => window.cth.missionClear(),
    spawnHire: (m) => spawnHire(m, { config, repo: floorRepo ?? '', scope }),
    // parkPty, not killPty: a kill would delete the worktree (and the quest's work).
    dismiss: async (a) => {
      if (a.ptyId) {
        const r = await window.cth.parkPty(a.ptyId);
        if (r && r.ok === false && !ptyAlreadyGone(r)) throw new Error(r.error ?? 'could not stop the agent');
        disposeTerminal(a.ptyId);
      }
      useStore.getState().removeAgent(a.id);
    },
    resume: (team: SavedTeam) => resumeTeamUnguarded(team, config),
    now: () => new Date().toISOString()
  };
}

export type LaunchMissionResult =
  | { ok: true; failures: string[]; notParked: string[] }
  | { ok: false; error: string; stale?: true };

/** Park the usual team, record the mission and spawn its agents. */
export async function launchMission(
  input: { need: string; manifests: HireManifest[]; confirmedIds: string[] },
  config: HarnessConfig
): Promise<LaunchMissionResult> {
  const st = useStore.getState();
  const blocked = missionBlocks(st.mission);
  if (blocked) return { ok: false, error: blocked };
  const floor = st.floorScope ?? { enabled: false, scope: [] };
  const scope = knownTeamsScope(floor);
  const summary = st.knownTeams.find((t) => t.id === st.currentTeamId)?.summary ?? '';
  const res = await startMission(missionDeps(config, scope), { ...input, scope, summary });
  if (!res.ok) return res;
  const next = useStore.getState();
  try { next.setMission(await window.cth.missionGet()); } catch (e) { console.warn('[mission] reload failed', e); }
  next.setCurrentTeamId(null);
  try { next.setKnownTeams(await window.cth.teamsList(scope)); } catch (e) { console.warn('[mission] teams reload failed', e); }
  return { ok: true, failures: res.failures, notParked: res.notParked };
}

/** End the quest: dismiss its agents, recall the usual team. Returns the notes to show. */
export async function finishMission(config: HarnessConfig): Promise<string[]> {
  const st = useStore.getState();
  const mission = st.mission;
  if (!mission) return [];
  const scope = knownTeamsScope(st.floorScope ?? { enabled: false, scope: [] });
  const { notes } = await endMission(missionDeps(config, scope), mission, scope);
  const next = useStore.getState();
  next.setMission(null);
  try { next.setKnownTeams(await window.cth.teamsList(scope)); } catch (e) { console.warn('[mission] teams reload failed', e); }
  return notes;
}
