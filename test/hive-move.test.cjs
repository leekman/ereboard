'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const loadTs = require('./load-ts.cjs');

const { moveTargetTaken, mergeLastRun } = loadTs('src/main/hiveMove.ts');

const id = (h) => h;
const base = { oldHome: '/h/old', movingRepos: ['/code/a'], normalize: id, holdsHarnessData: false };

// ─── moveTargetTaken (pure) ──────────────────────────────────────────────────

test('a move into an empty, unlinked folder is allowed', () => {
  assert.equal(moveTargetTaken('/h/new', { ...base, links: { '/code/a': '/h/old' } }), false);
});

test('a move into a folder that already holds hive data is refused', () => {
  assert.equal(moveTargetTaken('/h/new', { ...base, links: {}, holdsHarnessData: true }), true);
});

test('a move into the home of a closed hive (repo linked to it) is refused', () => {
  const links = { '/code/a': '/h/old', '/code/b': '/h/closed' };
  assert.equal(moveTargetTaken('/h/closed', { ...base, links }), true);
  assert.equal(moveTargetTaken('/h/new', { ...base, links }), false);
});

test('links are compared normalized; a moving repo never blocks its own move', () => {
  const links = { '/code/b': '~/closed/' };
  const normalize = (h) => h.replace('~', '/home/u').replace(/\/$/, '');
  assert.equal(moveTargetTaken('/home/u/closed', { ...base, links, normalize }), true);
  assert.equal(moveTargetTaken('/h/new', { ...base, movingRepos: ['/code/a'], links: { '/code/a': '/h/new' } }), false);
});

// ─── mergeLastRun (pure) ─────────────────────────────────────────────────────

test('mergeLastRun keeps the latest instant per rule', () => {
  assert.deepEqual(mergeLastRun({ compact: 5, clear: 1 }, undefined), { compact: 5, clear: 1 });
  assert.deepEqual(mergeLastRun({ compact: 5, clear: 1 }, { clear: 3 }), { compact: 5, clear: 3 });
  assert.deepEqual(mergeLastRun(undefined, { clear: 3 }), { clear: 3 });
});

// ─── Wiring in main ──────────────────────────────────────────────────────────

const main = () => readFileSync('src/main/index.ts', 'utf8');
const between = (src, from, to) => {
  const i = src.indexOf(from);
  assert.ok(i >= 0, `${from} found`);
  return src.slice(i, src.indexOf(to, i + from.length));
};

test("'move' refuses another hive's folder before creating anything", () => {
  const body = between(main(), 'async function moveHiveHome(', '\n}\n');
  const guard = body.indexOf('moveTargetTaken(target');
  assert.ok(guard > 0, 'guard present');
  assert.ok(guard < body.indexOf('ensureHarnessHome(newRaw)'), 'guard runs before the folder is created');
  assert.match(body, /if \(mode === 'move' && oldHome\) \{/);
  assert.match(body, /holdsHarnessData: existsSync\(newRaw\) && looksLikeHarness\(newRaw\) && readdirSync\(newRaw\)\.length > 0/);
  assert.match(body, /links: readConfig\(\)\.repoHarnesses \?\? \{\}/);
});

test("'move' re-keys the hive's per-agent state before the floors re-attach ('fresh' does not)", () => {
  const src = main();
  const body = between(src, 'async function moveFloorsHome(', '\n}\n');
  assert.match(body, /if \(mode === 'move'\) \{\s*relinkHive\(oldHome, newHome\);\s*if \(oldHome\) rekeyHiveState\(oldHome, newHome\);\s*\}/);
  assert.ok(body.indexOf('rekeyHiveState(') < body.lastIndexOf('reattachAndReload(floorIds, newHome)'));
  const rekey = between(src, 'function rekeyHiveState(', '\n}\n');
  assert.match(rekey, /rekeyPausedAgents\(paused, oldKey, newKey\)/);
  assert.match(rekey, /persist\.rekeyHistory\(oldKey, newKey\)/);
  assert.match(rekey, /persist\.setKv\(`\$\{CONTEXT_LAST_RUN_KV_KEY\}\.\$\{newKey\}`, merged\)/);
});
