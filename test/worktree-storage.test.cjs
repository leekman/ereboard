'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const loadTs = require('./load-ts.cjs');

const { classifyWorktree, harnessHomes, scanStorage, removeWorktrees, autoPurge } = loadTs('src/main/worktreeStorage.ts');

const g = (cwd, ...a) => execFileSync('git', a, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
const tmp = (p) => fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), p)));

/** A repo with one commit on `main`, and a harness folder next to it. */
function setup() {
  const repo = tmp('eb-st-repo-');
  g(repo, 'init', '-q', '-b', 'main');
  g(repo, 'config', 'user.email', 't@t.t');
  g(repo, 'config', 'user.name', 't');
  fs.writeFileSync(path.join(repo, 'a.txt'), 'a');
  g(repo, 'add', '.');
  g(repo, 'commit', '-q', '-m', 'init');
  const home = tmp('eb-st-home-');
  fs.mkdirSync(path.join(home, 'worktrees'));
  const add = (name) => {
    const wt = path.join(home, 'worktrees', name);
    g(repo, 'worktree', 'add', '-q', wt, '-b', name, 'main');
    return wt;
  };
  return { repo, home, add };
}

function commitIn(wt, file) {
  fs.writeFileSync(path.join(wt, file), file);
  g(wt, 'add', '.');
  g(wt, '-c', 'user.email=t@t.t', '-c', 'user.name=t', 'commit', '-q', '-m', file);
}

test('classifies a clean merged worktree as safe', async () => {
  const { repo, add } = setup();
  const wt = add('w1');
  const e = await classifyWorktree(wt, []);
  assert.equal(e.state, 'safe');
  assert.equal(e.branch, 'w1');
  assert.equal(e.repo, repo);
  assert.equal(e.name, 'w1');
  assert.equal(e.path, wt);
});

test('a commit not on main makes it unmerged', async () => {
  const { add } = setup();
  const wt = add('w2');
  commitIn(wt, 'b.txt');
  const e = await classifyWorktree(wt, []);
  assert.equal(e.state, 'unmerged');
  assert.equal(e.aheadCount, 1);
});

test('a merged branch is safe again', async () => {
  const { repo, add } = setup();
  const wt = add('w2');
  commitIn(wt, 'b.txt');
  g(repo, 'merge', '-q', 'w2');
  assert.equal((await classifyWorktree(wt, [])).state, 'safe');
});

test('an untracked file makes it dirty, node_modules does not', async () => {
  const { add } = setup();
  const wt = add('w3');
  fs.mkdirSync(path.join(wt, 'node_modules'));
  fs.writeFileSync(path.join(wt, 'node_modules', 'x'), 'x');
  assert.equal((await classifyWorktree(wt, [])).state, 'safe');
  fs.writeFileSync(path.join(wt, 'c.txt'), 'c');
  const e = await classifyWorktree(wt, []);
  assert.equal(e.state, 'dirty');
  assert.equal(e.dirtyCount, 1);
});

test('a live terminal inside it makes it active, even if dirty', async () => {
  const { add } = setup();
  const wt = add('w4');
  fs.writeFileSync(path.join(wt, 'c.txt'), 'c');
  assert.equal((await classifyWorktree(wt, [path.join(wt, 'sub')])).state, 'active');
});

test('a worktree whose repo is gone is an orphan', async () => {
  const { repo, add } = setup();
  const wt = add('w5');
  fs.rmSync(repo, { recursive: true, force: true });
  const e = await classifyWorktree(wt, []);
  assert.equal(e.state, 'orphan');
  assert.equal(e.repo, null);
});

test('a plain folder without .git is unknown, never an orphan', async () => {
  const { home } = setup();
  const dir = path.join(home, 'worktrees', 'plain');
  fs.mkdirSync(dir);
  assert.equal((await classifyWorktree(dir, [])).state, 'unknown');
});

test('a full clone inside worktrees is unknown, never an orphan', async () => {
  const { repo, home } = setup();
  const clone = path.join(home, 'worktrees', 'clone');
  g(home, 'clone', '-q', repo, clone);
  assert.equal((await classifyWorktree(clone, [])).state, 'unknown');
});

test('an orphan with a live agent inside is active', async () => {
  const { repo, add } = setup();
  const wt = add('o2');
  fs.rmSync(repo, { recursive: true, force: true });
  assert.equal((await classifyWorktree(wt, [wt])).state, 'active');
});

test('git unavailable makes a worktree unknown, never an orphan', async () => {
  const { add } = setup();
  const wt = add('nogit');
  fs.writeFileSync(path.join(wt, 'work.txt'), 'w');
  const saved = process.env.PATH;
  process.env.PATH = '/nonexistent';
  try {
    assert.equal((await classifyWorktree(wt, [])).state, 'unknown');
  } finally { process.env.PATH = saved; }
});

test('a detached HEAD with commits is unmerged without a branch', async () => {
  const { add } = setup();
  const wt = add('det');
  g(wt, 'checkout', '-q', '--detach');
  commitIn(wt, 'd.txt');
  const e = await classifyWorktree(wt, []);
  assert.equal(e.state, 'unmerged');
  assert.equal(e.branch, null);
  assert.equal(e.aheadCount, 1);
});

test('harnessHomes merges, dedupes and skips missing or non-harness folders', () => {
  const parent = tmp('eb-st-parent-');
  fs.mkdirSync(path.join(parent, 'b', 'hive'), { recursive: true });
  fs.mkdirSync(path.join(parent, 'a', 'rosters'), { recursive: true });
  fs.mkdirSync(path.join(parent, 'c'));
  fs.writeFileSync(path.join(parent, 'c', 'roster.json'), '{}');
  fs.mkdirSync(path.join(parent, 'project', 'worktrees'), { recursive: true });
  fs.writeFileSync(path.join(parent, 'file.txt'), 'x');
  const homes = harnessHomes(parent, { x: path.join(parent, 'a'), y: '/nope/does-not-exist' });
  assert.deepEqual(homes, [path.join(parent, 'a'), path.join(parent, 'b'), path.join(parent, 'c')],
    'a folder with no hive/, rosters/ or roster.json is not a harness');
});

test('scanStorage sorts by size and tolerates a harness without worktrees', async () => {
  const { home, add } = setup();
  const small = add('small');
  const big = add('big');
  fs.writeFileSync(path.join(big, 'big.bin'), Buffer.alloc(512 * 1024));
  void small;
  const bare = tmp('eb-st-bare-');
  const scan = await scanStorage([bare, home], []);
  assert.equal(scan.harnesses.length, 2);
  const h = scan.harnesses.find((x) => x.home === home);
  const b = scan.harnesses.find((x) => x.home === bare);
  assert.deepEqual(b.worktrees, []);
  assert.deepEqual(h.worktrees.map((w) => w.name), ['big', 'small']);
  assert.ok(h.worktrees[0].sizeBytes > h.worktrees[1].sizeBytes);
  assert.equal(scan.harnesses[0].home, home, 'the heavier harness comes first');
  assert.equal(scan.totalBytes, scan.harnesses.reduce((s, x) => s + x.sizeBytes, 0));
});

// ─── removeWorktrees ────────────────────────────────────────────────────────

test('removes a safe worktree and prunes the repo', async () => {
  const { repo, home, add } = setup();
  const wt = add('w1');
  const r = await removeWorktrees([wt], { homes: [home], confirmed: [], liveCwds: [] });
  assert.deepEqual(r, { removed: [wt], refused: [] });
  assert.equal(fs.existsSync(wt), false);
  assert.doesNotMatch(g(repo, 'worktree', 'list'), /w1/);
  assert.ok(g(repo, 'rev-parse', '--verify', 'w1'), 'the branch stays');
});

test('refuses dirty and unmerged without confirmation, removes them with it', async () => {
  const { home, add } = setup();
  const dirty = add('d1');
  fs.writeFileSync(path.join(dirty, 'x.txt'), 'x');
  const unmerged = add('u1');
  commitIn(unmerged, 'y.txt');
  const first = await removeWorktrees([dirty, unmerged], { homes: [home], confirmed: [], liveCwds: [] });
  assert.deepEqual(first.removed, []);
  assert.deepEqual(first.refused.map((x) => x.reason), ['needs-confirmation', 'needs-confirmation']);
  assert.ok(fs.existsSync(dirty) && fs.existsSync(unmerged));
  const second = await removeWorktrees([dirty, unmerged], { homes: [home], confirmed: [dirty, unmerged], liveCwds: [] });
  assert.deepEqual(second.removed, [dirty, unmerged]);
  assert.equal(fs.existsSync(dirty) || fs.existsSync(unmerged), false);
});

test('never removes an active worktree, even confirmed', async () => {
  const { home, add } = setup();
  const wt = add('a1');
  const r = await removeWorktrees([wt], { homes: [home], confirmed: [wt], liveCwds: [wt] });
  assert.deepEqual(r, { removed: [], refused: [{ path: wt, reason: 'active' }] });
  assert.ok(fs.existsSync(wt));
});

test('removes a locked safe worktree', async () => {
  const { repo, home, add } = setup();
  const wt = add('l1');
  g(repo, 'worktree', 'lock', wt);
  const r = await removeWorktrees([wt], { homes: [home], confirmed: [], liveCwds: [] });
  assert.deepEqual(r.removed, [wt]);
  assert.equal(fs.existsSync(wt), false);
});

test('removes an orphan whose repo is gone', async () => {
  const { repo, home, add } = setup();
  const wt = add('o1');
  fs.rmSync(repo, { recursive: true, force: true });
  const r = await removeWorktrees([wt], { homes: [home], confirmed: [], liveCwds: [] });
  assert.deepEqual(r.removed, [wt]);
  assert.equal(fs.existsSync(wt), false);
});

test('refuses a path outside the harness worktrees folder', async () => {
  const { home } = setup();
  const hive = path.join(home, 'hive');
  fs.mkdirSync(hive);
  const nested = path.join(home, 'worktrees', 'x', 'deep');
  fs.mkdirSync(nested, { recursive: true });
  const r = await removeWorktrees([hive, nested, path.join(home, 'worktrees')], { homes: [home], confirmed: [], liveCwds: [] });
  assert.deepEqual(r.removed, []);
  assert.deepEqual(r.refused.map((x) => x.reason), ['outside-harness', 'outside-harness', 'outside-harness']);
  assert.ok(fs.existsSync(hive) && fs.existsSync(nested));
});

test('refuses an unknown worktree without confirmation', async () => {
  const { home } = setup();
  const dir = path.join(home, 'worktrees', 'plain');
  fs.mkdirSync(dir);
  const r = await removeWorktrees([dir], { homes: [home], confirmed: [], liveCwds: [] });
  assert.deepEqual(r.refused.map((x) => x.reason), ['needs-confirmation']);
  assert.ok(fs.existsSync(dir));
  const ok = await removeWorktrees([dir], { homes: [home], confirmed: [dir], liveCwds: [] });
  assert.deepEqual(ok.removed, [dir]);
});

test('live cwds are re-read before each removal', async () => {
  const { home, add } = setup();
  const first = add('r1');
  const second = add('r2');
  let calls = 0;
  const live = () => (calls++ === 0 ? [] : [second]);
  const r = await removeWorktrees([first, second], { homes: [home], confirmed: [], liveCwds: live });
  assert.deepEqual(r.removed, [first]);
  assert.deepEqual(r.refused, [{ path: second, reason: 'active' }]);
});

test('dirtyCount counts files, not untracked folders', async () => {
  const { add } = setup();
  const wt = add('many');
  fs.mkdirSync(path.join(wt, 'newdir'));
  fs.writeFileSync(path.join(wt, 'newdir', 'one.txt'), '1');
  fs.writeFileSync(path.join(wt, 'newdir', 'two.txt'), '2');
  const e = await classifyWorktree(wt, []);
  assert.equal(e.state, 'dirty');
  assert.equal(e.dirtyCount, 2);
});

test('autoPurge removes only safe and orphan worktrees, and reports what it freed', async () => {
  const { home, add } = setup();
  const safe = add('s1');
  fs.writeFileSync(path.join(safe, 'big.bin'), Buffer.alloc(256 * 1024));
  g(safe, 'add', '.');
  g(safe, '-c', 'user.email=t@t.t', '-c', 'user.name=t', 'commit', '-q', '-m', 'big');
  const dirty = add('d1');
  fs.writeFileSync(path.join(dirty, 'x.txt'), 'x');
  const unmerged = add('u1');
  commitIn(unmerged, 'y.txt');
  const active = add('a1');
  const plain = path.join(home, 'worktrees', 'plain');
  fs.mkdirSync(plain);
  // s1 has a commit not on main → unmerged; merge it so it becomes safe.
  const repo = (await classifyWorktree(safe, [])).repo;
  g(repo, 'merge', '-q', 's1');
  const r = await autoPurge([home], () => [active]);
  assert.deepEqual(r.removed, [safe]);
  assert.ok(r.freedBytes >= 256 * 1024, `freed ${r.freedBytes}`);
  for (const kept of [dirty, unmerged, active, plain]) assert.ok(fs.existsSync(kept), `${kept} kept`);
});

test('autoPurge keeps a safe worktree holding ignored files, but not one with only node_modules', async () => {
  const { repo, home, add } = setup();
  fs.writeFileSync(path.join(repo, '.gitignore'), '.env\nnode_modules\n');
  g(repo, 'add', '.');
  g(repo, 'commit', '-q', '-m', 'ignore');
  const withEnv = add('env1');
  fs.writeFileSync(path.join(withEnv, '.env'), 'SECRET=1');
  const withDeps = add('deps1');
  fs.mkdirSync(path.join(withDeps, 'node_modules'));
  fs.writeFileSync(path.join(withDeps, 'node_modules', 'x.js'), 'x');
  assert.equal((await classifyWorktree(withEnv, [])).state, 'safe', 'still safe for a manual purge');
  const r = await autoPurge([home], () => []);
  assert.deepEqual(r.removed, [withDeps]);
  assert.ok(fs.existsSync(path.join(withEnv, '.env')), 'the .env survives the automatic purge');
});
