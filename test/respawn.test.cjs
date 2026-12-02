'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');

const loadTs = require('./load-ts.cjs');
const { restoreCwd, respawnTarget } = loadTs('src/renderer/src/store/respawn.ts');

test('restoreCwd: worktree vivant + workdir -> sous-dossier du worktree', () => {
  assert.deepEqual(
    restoreCwd({ cwd: '/repo', worktreePath: '/wt/a', workdir: 'packages/x' }, true),
    { cwd: '/wt/a/packages/x' }
  );
});

test('restoreCwd: worktree vivant sans workdir -> racine du worktree', () => {
  assert.deepEqual(restoreCwd({ cwd: '/repo', worktreePath: '/wt/a' }, true), { cwd: '/wt/a' });
});

test('restoreCwd: ancien agent sans workdir dont le cwd est dans le worktree -> cwd conserve', () => {
  assert.deepEqual(
    restoreCwd({ cwd: '/wt/a/packages/x', worktreePath: '/wt/a' }, true),
    { cwd: '/wt/a/packages/x' }
  );
});

test('restoreCwd: worktree mort -> a.cwd avec worktree-gone', () => {
  assert.deepEqual(
    restoreCwd({ cwd: '/repo/packages/x', worktreePath: '/wt/a', workdir: 'packages/x' }, false),
    { cwd: '/repo/packages/x', note: 'worktree-gone' }
  );
});

test('restoreCwd: pas de worktree -> a.cwd', () => {
  assert.deepEqual(restoreCwd({ cwd: '/repo/apps/web' }, false), { cwd: '/repo/apps/web' });
});

const { resolveRestoreCwd } = loadTs('src/renderer/src/store/respawn.ts');
const probes = (repo, dirs) => ({ isRepo: async () => repo, isDir: async (p) => dirs.includes(p) });

test('resolveRestoreCwd: sous-dossier present -> inchange', async () => {
  const r = await resolveRestoreCwd({ cwd: '/repo', worktreePath: '/wt', workdir: 'p/x' }, '/repo', probes(true, ['/wt/p/x']));
  assert.deepEqual(r, { cwd: '/wt/p/x', note: undefined, worktreeAlive: true, subGone: false });
});

test('resolveRestoreCwd: sous-dossier disparu, worktree vivant -> racine du worktree', async () => {
  const r = await resolveRestoreCwd({ cwd: '/repo', worktreePath: '/wt', workdir: 'p/x' }, '/repo', probes(true, []));
  assert.equal(r.cwd, '/wt');
  assert.equal(r.note, 'workdir-gone');
  assert.equal(r.subGone, true);
});

test('resolveRestoreCwd: worktree mort + sous-dossier disparu -> floorRepo, garde worktree-gone', async () => {
  const r = await resolveRestoreCwd({ cwd: '/repo/p/x', worktreePath: '/wt', workdir: 'p/x' }, '/repo', probes(false, []));
  assert.equal(r.cwd, '/repo');
  assert.equal(r.note, 'worktree-gone');
  assert.equal(r.subGone, true);
});

test('resolveRestoreCwd: sans worktree, workdir disparu -> floorRepo', async () => {
  const r = await resolveRestoreCwd({ cwd: '/repo/p/x', workdir: 'p/x' }, '/repo', probes(false, []));
  assert.deepEqual([r.cwd, r.note], ['/repo', 'workdir-gone']);
});

test('resolveRestoreCwd: cwd du premier lancement dans le worktree et present -> prefere a workdir', async () => {
  const r = await resolveRestoreCwd(
    { cwd: '/wt/apps/web', worktreePath: '/wt', workdir: 'p/x' }, '/repo', probes(true, ['/wt/apps/web', '/wt/p/x'])
  );
  assert.deepEqual(r, { cwd: '/wt/apps/web', note: undefined, worktreeAlive: true, subGone: false });
});

test('resolveRestoreCwd: cwd dans le worktree mais disparu -> repli sur workdir', async () => {
  const r = await resolveRestoreCwd(
    { cwd: '/wt/apps/web', worktreePath: '/wt', workdir: 'p/x' }, '/repo', probes(true, ['/wt/p/x'])
  );
  assert.deepEqual(r, { cwd: '/wt/p/x', note: undefined, worktreeAlive: true, subGone: false });
});

// Cas réel (étage globalexam) : une relance précédente après purge du worktree a
// gardé l'ancien cwd (dans le worktree mort) et oublié worktreePath + workdir.
// Sans repli, le spawn suivant échoue sur « cwd does not exist ».
test('resolveRestoreCwd: ni worktree ni workdir, cwd disparu -> floorRepo', async () => {
  const r = await resolveRestoreCwd({ cwd: '/wt-mort/p/x' }, '/repo', probes(false, []));
  assert.deepEqual([r.cwd, r.subGone], ['/repo', true]);
});

test('resolveRestoreCwd: ni worktree ni workdir, cwd present -> inchange', async () => {
  const r = await resolveRestoreCwd({ cwd: '/repo/apps/web' }, '/repo', probes(false, ['/repo/apps/web']));
  assert.deepEqual(r, { cwd: '/repo/apps/web', note: undefined, worktreeAlive: false, subGone: false });
});

test('resolveRestoreCwd: worktree mort sans workdir, cwd dans le worktree -> floorRepo', async () => {
  const r = await resolveRestoreCwd({ cwd: '/wt/p/x', worktreePath: '/wt' }, '/repo', probes(false, []));
  assert.deepEqual([r.cwd, r.note, r.subGone], ['/repo', 'worktree-gone', true]);
});

const respawnProbes = (dirs, branches) => ({
  isDir: async (p) => dirs.includes(p),
  hasBranch: async (repo, b) => branches.includes(`${repo}:${b}`)
});

test('respawnTarget: worktree vivant -> on y rentre sans ré-isoler', async () => {
  const a = { id: 'balin-1', cwd: '/h/worktrees/balin-1', worktreePath: '/h/worktrees/balin-1' };
  assert.deepEqual(await respawnTarget(a, { cwd: '/h/worktrees/balin-1' }, '/code/app', respawnProbes([], [])),
    { cwd: '/h/worktrees/balin-1', isolate: false, workdir: undefined });
});

test('respawnTarget: worktree supprimé, branche présente -> ré-isolé au même sous-dossier', async () => {
  const a = { id: 'balin-1', cwd: '/h/worktrees/balin-1/pkg', worktreePath: '/h/worktrees/balin-1', workdir: 'pkg' };
  const r = await respawnTarget(a, { cwd: '/code/app', note: 'worktree-gone' }, '/code/app',
    respawnProbes(['/code/app/pkg'], ['/code/app:agent/balin-1']));
  assert.deepEqual(r, { cwd: '/code/app/pkg', isolate: true, workdir: 'pkg' });
});

test('respawnTarget: sous-dossier disparu du dépôt -> ré-isolé à la racine, workdir oublié', async () => {
  const a = { id: 'balin-1', cwd: '/h/worktrees/balin-1/pkg', worktreePath: '/h/worktrees/balin-1', workdir: 'pkg' };
  const r = await respawnTarget(a, { cwd: '/code/app', note: 'worktree-gone' }, '/code/app',
    respawnProbes([], ['/code/app:agent/balin-1']));
  assert.deepEqual(r, { cwd: '/code/app', isolate: true, workdir: undefined });
});

test('respawnTarget: branche absente, agent d\'un autre dépôt -> ré-isolé depuis son propre dossier', async () => {
  const a = { id: 'balin-1', cwd: '/code/other', worktreePath: '/h/worktrees/balin-1' };
  const r = await respawnTarget(a, { cwd: '/code/other', note: 'worktree-gone' }, '/code/app', respawnProbes([], []));
  assert.deepEqual(r, { cwd: '/code/other', isolate: true, workdir: undefined });
});

test('respawnTarget: branche purgée aussi, repli sur le dépôt de l\'étage -> worktree neuf au même sous-dossier', async () => {
  const a = { id: 'balin-1', cwd: '/h/worktrees/balin-1/pkg', worktreePath: '/h/worktrees/balin-1', workdir: 'pkg' };
  const r = await respawnTarget(a, { cwd: '/code/app', note: 'worktree-gone' }, '/code/app',
    respawnProbes(['/code/app/pkg'], []));
  assert.deepEqual(r, { cwd: '/code/app/pkg', isolate: true, workdir: 'pkg' });
});

const { recoverLostWorktree } = loadTs('src/renderer/src/store/respawn.ts');

test('recoverLostWorktree: cwd dans worktrees/<id>/sous-dossier -> worktreePath + workdir reconstruits', () => {
  const r = recoverLostWorktree({ id: 'gegen-x1', cwd: '/h/g/worktrees/gegen-x1/packages/services/gegen' });
  assert.deepEqual([r.worktreePath, r.workdir], ['/h/g/worktrees/gegen-x1', 'packages/services/gegen']);
});

test('recoverLostWorktree: cwd = racine du worktree -> sans workdir', () => {
  const r = recoverLostWorktree({ id: 'gegen-x1', cwd: '/h/g/worktrees/gegen-x1' });
  assert.deepEqual([r.worktreePath, r.workdir], ['/h/g/worktrees/gegen-x1', undefined]);
});

test('recoverLostWorktree: worktreePath présent, cwd hors worktrees, ou autre id -> inchangé', () => {
  const kept = { id: 'a', cwd: '/h/worktrees/a/p', worktreePath: '/h/worktrees/a' };
  assert.equal(recoverLostWorktree(kept), kept);
  const plain = { id: 'a', cwd: '/code/app' };
  assert.equal(recoverLostWorktree(plain), plain);
  const prefix = { id: 'a', cwd: '/h/worktrees/ab/p' };
  assert.equal(recoverLostWorktree(prefix), prefix);
});

test('respawnTarget: agent jamais isolé -> inchangé', async () => {
  const r = await respawnTarget({ id: 'x', cwd: '/code/app' }, { cwd: '/code/app' }, '/code/app', respawnProbes([], []));
  assert.deepEqual(r, { cwd: '/code/app', isolate: false, workdir: undefined });
});
