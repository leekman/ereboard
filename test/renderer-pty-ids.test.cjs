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

test('the renderer keys an ephemeral worker by the PTY id main gave it', () => {
  const hive = fs.readFileSync(path.join(__dirname, '..', 'src', 'renderer', 'src', 'hooks', 'useHive.ts'), 'utf8');
  assert.match(hive, /ptyId: rec\.ptyId \?\? rec\.id/);
});

test('isPtyIdOfHive: only `pty-<key>-<agent>` of that hive', () => {
  const loadTs = require('./load-ts.cjs');
  const { isPtyIdOfHive, ptyIdFor } = loadTs('src/shared/ptyIds.ts');
  assert.equal(isPtyIdOfHive(ptyIdFor('abcd1234', 'alice'), 'abcd1234'), true);
  assert.equal(isPtyIdOfHive('pty-abcd1234-god', 'abcd1234'), true);
  assert.equal(isPtyIdOfHive('pty-abcd1234-alice', 'ffff0000'), false);
  assert.equal(isPtyIdOfHive('pty-alice', 'abcd1234'), false);
  assert.equal(isPtyIdOfHive('pty-god', 'abcd1234'), false);
  assert.equal(isPtyIdOfHive('pty-abcd1234-', 'abcd1234'), false);
});
