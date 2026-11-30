'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const { harnessKey, normalizeHome } = loadTs('src/main/harnessKey.ts');
const { ptyIdFor, godPtyIdFor, isGodPtyId, GOD_ID } = loadTs('src/shared/ptyIds.ts');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'md-hkey-'));
test.after(() => fs.rmSync(tmp, { recursive: true, force: true }));

test('harnessKey is 8 hex chars and stable', () => {
  const a = path.join(tmp, 'a');
  assert.match(harnessKey(a), /^[0-9a-f]{8}$/);
  assert.equal(harnessKey(a), harnessKey(a));
});

test('harnessKey ignores trailing slash and expands ~', () => {
  const a = path.join(tmp, 'a');
  fs.mkdirSync(a, { recursive: true });
  assert.equal(harnessKey(a + '/'), harnessKey(a));
  assert.equal(harnessKey('~'), harnessKey(os.homedir()));
  assert.equal(normalizeHome(a + '/'), normalizeHome(a));
});

test('different homes give different keys', () => {
  assert.notEqual(harnessKey(path.join(tmp, 'a')), harnessKey(path.join(tmp, 'b')));
});

test('a symlinked home gives the same key and normalizeHome as the real dir', () => {
  const real = path.join(tmp, 'real');
  const link = path.join(tmp, 'link');
  fs.mkdirSync(real, { recursive: true });
  fs.symlinkSync(real, link);
  assert.equal(normalizeHome(link), normalizeHome(real));
  assert.equal(harnessKey(link), harnessKey(real));
});

test('ptyIdFor / godPtyIdFor / isGodPtyId', () => {
  assert.equal(GOD_ID, 'god');
  assert.equal(ptyIdFor('abcd1234', 'alice'), 'pty-abcd1234-alice');
  assert.equal(godPtyIdFor('abcd1234'), 'pty-abcd1234-god');
  assert.ok(isGodPtyId('pty-god'));
  assert.ok(isGodPtyId('pty-abcd1234-god'));
  assert.ok(!isGodPtyId('pty-abcd1234-alice'));
  assert.ok(!isGodPtyId('pty-abcd1234-xgod'));
});
