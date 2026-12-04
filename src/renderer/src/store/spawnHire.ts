/**
 * Launch an agent from a hire manifest without the Add Agent modal — used by a
 * mission launch, which spawns several at once. No React state; touches only the
 * store and the bridge. Does not touch `registeredRepos`.
 */
import type { HireManifest } from '@shared/hire';
import { leastUsedAccent } from '@shared/agentAccent';
import { inferAgentProvider, tokenizeCommand, type AgentProvider, type HarnessConfig } from './config';
import { useStore, type Agent } from './store';
import { floorPtyId } from './floorPty';
import { seedHireCwd } from '../components/composeTeamFlow';
import { buildAgentRecord, hireAgentId, hireCommandFor } from './hireRecord';
import type { AccentColorName } from '@/design/tokens';

const ACCENTS: AccentColorName[] = ['coral', 'mint', 'sky', 'lemon', 'lilac', 'peach'];

export async function spawnHire(
  m: HireManifest,
  ctx: { config: HarnessConfig; repo: string; scope: readonly string[] }
): Promise<{ agent: Agent } | { error: string }> {
  const cwd = await seedHireCwd(ctx.repo, m.workdir, ctx.scope, (rel) => window.cth.floorResolveWorkdir(rel));
  const name = m.name.trim();
  const accent: AccentColorName = ACCENTS.includes(m.accent as AccentColorName)
    ? (m.accent as AccentColorName)
    : leastUsedAccent(useStore.getState().agents.map((a) => a.accent));
  const id = hireAgentId(name, Date.now(), true);
  const ptyId = floorPtyId(id);
  if (!ptyId) return { error: 'no hive' };

  const provider: AgentProvider = m.provider ?? inferAgentProvider(ctx.config.defaultCommand);
  const command = hireCommandFor(ctx.config, m);
  const [exe, ...args] = tokenizeCommand(command.trim());
  const isolate = m.isolate ?? false;
  const res = await window.cth.spawnPty({
    id: ptyId,
    cwd,
    command: exe,
    provider,
    args,
    cols: 100,
    rows: 30,
    isolate,
    hive: {
      id,
      name,
      provider,
      cwd,
      role: m.description?.trim() || undefined,
      capabilities: m.capabilities
    }
  });
  if (!res.ok) return { error: res.error ?? 'spawn failed' };

  const spawnedCwd = res.cwd || cwd;
  const agent = buildAgentRecord({
    id,
    name,
    accent,
    description: m.description,
    goal: m.goal,
    projectCwd: isolate ? cwd.trim() : spawnedCwd,
    spawnedCwd,
    ptyId,
    command,
    provider,
    model: m.model,
    worktreePath: res.worktreePath,
    seedPrompt: res.seedPrompt,
    floorRepo: ctx.repo,
    pickedCwd: cwd
  });
  useStore.getState().addAgent(agent);
  return { agent };
}
