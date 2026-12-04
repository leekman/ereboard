/**
 * Pure pieces of "launch an agent": the spawn command of a manifest, the agent
 * id, and the Agent record built once the PTY is up. No window, no store value
 * import — shared by AddAgentModal and spawnHire, loaded by test/spawn-hire.test.cjs.
 */
import { foldAccents } from '@shared/dwarfNames';
import type { HireManifest } from '@shared/hire';
import type { AccentColorName } from '@/design/tokens';
import type { Agent } from './store';
import { buildSpawnCommand, inferAgentProvider, type AgentProvider, type HarnessConfig } from './config';
import { workdirOf } from '../components/composeTeamFlow';

function basename(path: string): string {
  return path.split('/').filter(Boolean).pop() ?? path;
}

/** The locally-built spawn command for a manifest: provider preset + model
 *  from the LOCAL config builder, with the manifest's validated flags
 *  appended. A manifest can never name the binary itself. */
export function hireCommandFor(config: HarnessConfig, m: HireManifest): string {
  const prov: AgentProvider = m.provider ?? inferAgentProvider(config.defaultCommand);
  const base = buildSpawnCommand(config, m.model, prov, m.effort);
  return m.commandFlags?.length ? `${base} ${m.commandFlags.join(' ')}` : base;
}

let hireSeq = 0;

/** `<slug>-<base36 time>`; `unique` appends a per-process counter so agents of
 *  the same name spawned in the same millisecond (a mission launch) differ. */
export function hireAgentId(name: string, now: number = Date.now(), unique = false): string {
  const base = `${foldAccents(name).toLowerCase().replace(/[^a-z0-9]+/g, '-')}-${now.toString(36)}`;
  return unique ? `${base}${(hireSeq++).toString(36)}` : base;
}

export interface AgentRecordParams {
  id: string;
  name: string;
  accent: AccentColorName;
  description?: string;
  goal?: string;
  /** The folder the agent belongs to (the picked one when isolated, else where it runs). */
  projectCwd: string;
  /** Where main actually spawned it (the worktree when isolated). */
  spawnedCwd: string;
  ptyId: string;
  command: string;
  provider: AgentProvider;
  model?: string;
  worktreePath?: string;
  seedPrompt?: string;
  floorRepo: string | null;
  /** The folder as picked, before any isolation. */
  pickedCwd: string;
  resumeNotFound?: boolean;
}

export function buildAgentRecord(p: AgentRecordParams): Agent {
  return {
    id: p.id,
    name: p.name.trim(),
    accent: p.accent,
    description: p.description?.trim() || 'a fresh harness',
    project: basename(p.projectCwd),
    tmuxTarget: '',
    cwd: p.spawnedCwd,
    goal: p.goal?.trim() || undefined,
    status: 'idle',
    action: p.resumeNotFound ? 'session not found — fresh start' : 'starting up',
    progress: 0,
    ptyId: p.ptyId,
    command: p.command.trim(),
    provider: p.provider,
    model: p.model,
    // Persist the resolved worktree path (set only when isolation provisioned
    // one) so a restart can re-enter this exact worktree — see restoreTeam.
    worktreePath: p.worktreePath,
    // A type-into-tui engine hands its hive protocol back here instead of on
    // argv; useHive types it into the TUI after boot.
    seedPrompt: p.seedPrompt,
    // Sub-project of the floor repo the user picked (before any isolation),
    // so a restore or a resume restarts in the same sub-folder.
    workdir: workdirOf(p.floorRepo, p.projectCwd) ?? workdirOf(p.floorRepo, p.pickedCwd),
    recentTextTs: Date.now()
  };
}
