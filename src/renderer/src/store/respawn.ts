import { floorRepo as storeFloorRepo, type Agent, type PersistedAgent } from './store';
import { buildSpawnCommand, inferAgentProvider, tokenizeCommand, type HarnessConfig } from './config';
import { roleForHiveSpawn } from '@shared/agentRole';
import { floorPtyId } from './floorPty';
import { agentBranchFor } from '@shared/agentBranch';

export type RestoreNote = 'worktree-gone' | 'workdir-gone';

function joinPath(root: string, sub: string): string {
  const rel = sub.replace(/^\/+|\/+$/g, '');
  return rel ? `${root.replace(/\/+$/, '')}/${rel}` : root;
}

/** Où relancer un agent. Pur : `worktreeAlive` vient d'une sonde faite par l'appelant.
 *  Worktree vivant → on rentre dans son sous-dossier (`workdir`) ; un agent plus
 *  ancien sans `workdir` dont le `cwd` est déjà dans le worktree garde ce `cwd`
 *  plutôt que de retomber sur la racine. Worktree mort → `a.cwd` + note. */
export function restoreCwd(
  a: { cwd: string; worktreePath?: string; workdir?: string },
  worktreeAlive: boolean
): { cwd: string; note?: RestoreNote } {
  if (!a.worktreePath) return { cwd: a.cwd };
  if (!worktreeAlive) return { cwd: a.cwd, note: 'worktree-gone' };
  if (a.workdir !== undefined) return { cwd: joinPath(a.worktreePath, a.workdir) };
  const root = a.worktreePath.replace(/\/+$/, '');
  if (a.cwd.startsWith(`${root}/`)) return { cwd: a.cwd };
  return { cwd: a.worktreePath };
}

async function dirExists(path: string): Promise<boolean> {
  try {
    const st = await window.cth.statAbs(path);
    return !!st?.exists && !st.isFile;
  } catch {
    return false;
  }
}

export interface RestoreProbes {
  isRepo: (path: string) => Promise<boolean>;
  isDir: (path: string) => Promise<boolean>;
}

const defaultProbes: RestoreProbes = {
  isRepo: (p) => window.cth.gitIsRepo(p),
  isDir: dirExists
};

export interface RespawnProbes {
  isDir: (path: string) => Promise<boolean>;
  hasBranch: (repo: string, branch: string) => Promise<boolean>;
}

const defaultRespawnProbes: RespawnProbes = {
  isDir: dirExists,
  hasBranch: async (repo, branch) => {
    try {
      const r = await window.cth.gitBranches(repo);
      return !('error' in r) && r.local.includes(branch);
    } catch { return false; }
  }
};

/** Un agent isolé dont le worktree a été perdu par une ancienne relance : son
 *  `worktreePath` et son `workdir` ont disparu, mais son `cwd` pointe encore dans
 *  `…/worktrees/<id>/…`. On les reconstruit depuis ce chemin pour qu'il soit
 *  ré-isolé au lieu de tourner dans le dépôt de l'utilisateur. */
export function recoverLostWorktree<T extends { id: string; cwd: string; worktreePath?: string; workdir?: string }>(a: T): T {
  if (a.worktreePath || !a.cwd) return a;
  const marker = `/worktrees/${a.id.replace(/[^A-Za-z0-9._-]/g, '-')}`;
  const i = a.cwd.indexOf(marker);
  if (i < 0) return a;
  const end = i + marker.length;
  if (end < a.cwd.length && a.cwd[end] !== '/') return a;
  const rest = a.cwd.slice(end).replace(/^\/+|\/+$/g, '');
  return { ...a, worktreePath: a.cwd.slice(0, end), workdir: a.workdir ?? (rest || undefined) };
}

/** Où et comment relancer, une fois le cwd résolu. Worktree vivant (ou agent
 *  jamais isolé) : on y rentre tel quel. Worktree supprimé (à la main ou depuis
 *  Réglages → Stockage) : l'agent est TOUJOURS ré-isolé, jamais lâché dans le
 *  dépôt de l'utilisateur. Si sa branche `agent/<id>` est dans le dépôt de l'étage
 *  (ou s'il n'a plus d'autre dossier que celui-ci), on part de ce dépôt, au même
 *  sous-dossier s'il existe ; le main reprend la branche (commits conservés) ou en
 *  crée une neuve. Sinon (agent d'un autre dépôt), on isole depuis son propre
 *  dossier. */
export async function respawnTarget(
  a: { workdir?: string; worktreePath?: string },
  resolved: { cwd: string; note?: RestoreNote },
  floorRepo: string | null,
  probes: RespawnProbes = defaultRespawnProbes
): Promise<{ cwd: string; isolate: boolean; workdir: string | undefined }> {
  const keep = { cwd: resolved.cwd, isolate: false, workdir: a.workdir };
  if (resolved.note !== 'worktree-gone' || !a.worktreePath) return keep;
  const fromFloor = !!floorRepo && (
    resolved.cwd === floorRepo || await probes.hasBranch(floorRepo, agentBranchFor(a.worktreePath))
  );
  if (!fromFloor || !floorRepo) return { cwd: resolved.cwd, isolate: true, workdir: undefined };
  if (a.workdir) {
    const sub = joinPath(floorRepo, a.workdir);
    if (await probes.isDir(sub)) return { cwd: sub, isolate: true, workdir: a.workdir };
  }
  return { cwd: floorRepo, isolate: true, workdir: undefined };
}

/** `restoreCwd` + sondes : choisit le cwd de reprise (worktree vivant : `a.cwd`
 *  d'abord s'il y est et existe, sinon `workdir`) puis, si le sous-dossier a
 *  disparu, retombe sur la racine (worktree vivant, sinon dépôt de l'étage).
 *  Partagé par la reprise d'équipe et la relance d'un PTY mort. `note` garde la
 *  première cause (`worktree-gone` n'est pas écrasé par `workdir-gone`) ;
 *  `subGone` dit que le sous-dossier est introuvable. */
export async function resolveRestoreCwd(
  a: { cwd: string; worktreePath?: string; workdir?: string },
  floorRepo: string | null,
  probes: RestoreProbes = defaultProbes
): Promise<{ cwd: string; note?: RestoreNote; worktreeAlive: boolean; subGone: boolean }> {
  const worktreeAlive = a.worktreePath ? await probes.isRepo(a.worktreePath) : false;
  // Worktree vivant : le cwd du premier lancement, s'il est dans le worktree et
  // existe encore, est celui que `--resume` attend ; `workdir` n'est qu'un repli.
  if (worktreeAlive && a.worktreePath && a.workdir !== undefined) {
    const root = a.worktreePath.replace(/\/+$/, '');
    const cwd = a.cwd.replace(/\/+$/, '');
    if ((cwd === root || cwd.startsWith(`${root}/`)) && await probes.isDir(a.cwd)) {
      return { cwd: a.cwd, note: undefined, worktreeAlive, subGone: false };
    }
  }
  const picked = restoreCwd(a, worktreeAlive);
  let cwd = picked.cwd;
  let note: RestoreNote | undefined = picked.note;
  let subGone = false;
  // Hors worktree vivant, on vérifie toujours que le cwd existe : une entrée
  // abîmée (cwd dans un worktree supprimé, sans worktreePath ni workdir) doit
  // retomber sur le dépôt de l'étage au lieu d'échouer au spawn.
  const checkSub = worktreeAlive ? cwd !== a.worktreePath : true;
  if (checkSub && !(await probes.isDir(cwd))) {
    cwd = (worktreeAlive ? a.worktreePath : floorRepo) ?? a.cwd;
    note = note ?? 'workdir-gone';
    subGone = true;
  }
  return { cwd, note, worktreeAlive, subGone };
}

/** Relance un agent avec son id d'origine (reprise de session). Le corps par agent
 *  de `useRestoreTeam`, réutilisable. Ne touche pas au store : l'appelant ajoute
 *  l'agent retourné. `error` contient « already exists » quand un PTY du même id
 *  tourne déjà. */
export async function respawnAgent(
  saved: PersistedAgent,
  config: HarnessConfig | null
): Promise<{ agent: Agent | null; error?: string; fresh?: boolean; note?: string }> {
  const a = recoverLostWorktree(saved);
  try {
    const provider = inferAgentProvider(a.command, a.provider);
    const command = (a.command ?? '').trim() || (config ? buildSpawnCommand(config, a.model, provider) : '');
    if (!command || !a.cwd) {
      // Pas de recette de spawn (entrée antérieure à `command`, sans config).
      return { agent: null, error: 'no saved command' };
    }
    const [exe, ...args] = tokenizeCommand(command);
    // Toujours recalculé : un `a.ptyId` persisté peut avoir l'ancien format (`pty-alice`).
    const ptyId = floorPtyId(a.id);
    if (!ptyId) return { agent: null, error: 'no hive' };
    // Le worktree d'un agent isolé survit au redémarrage : on y rentre (au bon
    // sous-dossier) au lieu de le ré-isoler. S'il a été supprimé, gitIsRepo est faux
    // et on retombe sur le cwd d'origine.
    const resolved = await resolveRestoreCwd(a, storeFloorRepo);
    const { note } = resolved;
    const worktreeGone = note === 'worktree-gone';
    const { cwd, isolate, workdir } = await respawnTarget(a, resolved, storeFloorRepo);
    // Re-isolated: respawnTarget already checked the sub-folder in the floor's repo.
    const subGone = isolate ? workdir !== a.workdir : resolved.subGone;
    if (worktreeGone) {
      console.warn(`[restore] worktree gone for ${a.id} (${a.worktreePath}); re-isolating from ${cwd}`);
    }
    if (subGone) console.warn(`[restore] workdir gone for ${a.id}; falling back to ${cwd}`);
    const res = await window.cth.spawnPty({
      id: ptyId,
      cwd,
      command: exe,
      provider,
      args,
      cols: 100,
      rows: 30,
      // Worktree vivant : on y entre. Supprimé : on le recrée (même chemin, même branche).
      isolate,
      reuseWorktree: isolate,
      // Reprend la session CLI précédente si elle est enregistrée ; sans effet sinon.
      resume: true,
      hive: { id: a.id, name: a.name, provider, cwd, isPo: a.isPo, role: roleForHiveSpawn(a) }
    });
    if (!res.ok) {
      if (!(res.error ?? '').includes('already exists')) console.error('[restore] spawn failed for', a.id, res.error);
      return { agent: null, error: res.error ?? 'spawn failed' };
    }
    return {
      agent: {
        ...a,
        // Le cwd réellement utilisé (repli compris), sinon la prochaine reprise
        // repartirait d'un dossier qui n'existe plus.
        cwd: res.cwd ?? cwd,
        provider,
        ptyId,
        archived: false,
        status: 'idle',
        action: worktreeGone && !res.worktreePath
          ? 'worktree gone — using base repo'
          : subGone ? 'subfolder gone — using repo root' : 'starting up',
        // Worktree recréé : son chemin ; disparu sans recréation possible : oublié.
        worktreePath: worktreeGone ? res.worktreePath : a.worktreePath,
        // Sous-projet disparu : on repart de la racine.
        workdir: isolate ? workdir : subGone ? undefined : a.workdir,
        // Un moteur type-into-tui démarre nu et rend le seed ici ; useHive le tape après le boot.
        seedPrompt: res.seedPrompt,
        recentTextTs: Date.now()
      },
      fresh: res.resumeNotFound ? true : undefined,
      note
    };
  } catch (e) {
    console.error('[restore] error for', a.id, e);
    return { agent: null, error: e instanceof Error ? e.message : String(e) };
  }
}
