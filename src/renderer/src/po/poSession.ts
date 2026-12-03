import { floorRepo, useStore, type Agent } from '@/store/store';
import { floorPtyId } from '@/store/floorPty';
import { buildSpawnCommand, tokenizeCommand } from '@/store/config';
import { PO_NAME, PO_ROLE, poAgentId } from './poAgent';

/** Lance (ou relance) le PO de l'étage au repo racine, sans worktree. `fresh` : repart d'une
 *  session neuve (tue le PTY vivant) ; sinon reprend la session CLI enregistrée. */
export async function startPo(opts: { fresh: boolean }): Promise<{ ok: boolean; error?: string }> {
  if (!floorRepo) return { ok: false, error: 'floor has no repo' };
  const id = poAgentId(floorRepo);
  const ptyId = floorPtyId(id);
  if (!ptyId) return { ok: false, error: 'floor has no hive' };

  const config = await window.cth.getConfig();
  const provider = config.godProvider ?? 'claude';

  if (opts.fresh) {
    const live = await window.cth.listPtys().catch(() => []);
    if (live.some((p) => p.id === ptyId)) await window.cth.killPty(ptyId);
  }

  const command = buildSpawnCommand(config, undefined, provider);
  const [exe, ...args] = tokenizeCommand(command.trim());
  const res = await window.cth.spawnPty({
    id: ptyId,
    cwd: floorRepo,
    command: exe,
    provider,
    args,
    cols: 100,
    rows: 30,
    isolate: false,
    resume: !opts.fresh,
    hive: { id, name: PO_NAME, provider, cwd: floorRepo, isPo: true, role: PO_ROLE }
  });
  if (!res.ok) return { ok: false, error: res.error ?? 'spawn failed' };

  const store = useStore.getState();
  const patch: Partial<Agent> = { ptyId, command: command.trim(), provider, cwd: floorRepo, isPo: true, description: PO_ROLE };
  if (store.agents.some((a) => a.id === id)) {
    store.updateAgent(id, patch);
  } else {
    store.addAgent({
      id,
      name: PO_NAME,
      description: PO_ROLE,
      accent: 'lilac',
      project: 'hive',
      tmuxTarget: '',
      cwd: floorRepo,
      status: 'idle',
      action: 'designing',
      progress: 0,
      ptyId,
      command: command.trim(),
      provider,
      isPo: true,
      recentTextTs: Date.now()
    });
  }
  return { ok: true };
}
