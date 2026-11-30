'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..', 'src', 'renderer', 'src');
function walk(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = path.join(dir, e.name);
    return e.isDirectory() ? walk(p) : /\.(ts|tsx)$/.test(e.name) ? [p] : [];
  });
}

test('no renderer file builds a PTY id by hand', () => {
  const offenders = walk(root).filter((f) => /`pty-\$\{/.test(fs.readFileSync(f, 'utf8')));
  assert.deepEqual(offenders, []);
});

test('useHive uses the hive-qualified god id and the shared GOD_ID', () => {
  const src = fs.readFileSync(path.join(root, 'hooks', 'useHive.ts'), 'utf8');
  assert.match(src, /godPtyIdFor/);
  assert.match(src, /isGodPtyId/);
  assert.doesNotMatch(src, /^const GOD_ID = /m);
});

test('respawn recomputes the PTY id and ignores a persisted one', () => {
  const src = fs.readFileSync(path.join(root, 'store', 'respawn.ts'), 'utf8');
  assert.doesNotMatch(src, /a\.ptyId \?\?/);
  assert.match(src, /floorPtyId\(a\.id\)/);
});

test('floorPtyId: null without a hive (not cached), qualified once bound', () => {
  const loadTs = require('./load-ts.cjs');
  const { floorHiveKey, floorPtyId } = loadTs('src/renderer/src/store/floorPty.ts');
  let key = null;
  let calls = 0;
  global.window = { cth: { hiveKeySync: () => { calls++; return key; } } };
  try {
    assert.equal(floorHiveKey(), null);
    assert.equal(floorPtyId('alice'), null);
    key = 'abcd1234';
    assert.equal(floorPtyId('alice'), 'pty-abcd1234-alice');
    assert.equal(floorPtyId('god'), 'pty-abcd1234-god');
    const before = calls;
    floorPtyId('bob');
    assert.equal(calls, before, 'a bound key is read once');
  } finally { delete global.window; }
});

test('main spawns ephemeral workers on a hive-qualified PTY id', () => {
  const src = fs.readFileSync(path.join(__dirname, '..', 'src', 'main', 'index.ts'), 'utf8');
  assert.match(src, /const workerPtyId = ptyIdFor\(rt\.key, workerId\)/);
  assert.match(src, /id: workerPtyId, cwd, command: bin/);
  assert.match(src, /ptyId: workerPtyId,\n/);
  assert.match(src, /ptyManager\.kill\(rec\.ptyId\)/);
  assert.doesNotMatch(src, /ptyManager\.(kill|idleFor)\(workerId\)/);
  assert.doesNotMatch(src, /teardownPty\(rt, workerId\)/);
  const hive = fs.readFileSync(path.join(__dirname, '..', 'src', 'renderer', 'src', 'hooks', 'useHive.ts'), 'utf8');
  assert.match(hive, /ptyId: rec\.ptyId \?\? rec\.id/);
});

test('worker broker grants are keyed by the hive-qualified PTY id', () => {
  const src = fs.readFileSync(path.join(__dirname, '..', 'src', 'main', 'index.ts'), 'utf8');
  assert.match(src, /integrationBroker\.grant\(workerPtyId, /);
  assert.match(src, /integrationBroker\.revoke\(workerPtyId\)/);
  assert.doesNotMatch(src, /integrationBroker\.(grant|revoke)\(workerId/);
  assert.doesNotMatch(src, /integrationBroker\.revoke\(workerRec/);
});
