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
