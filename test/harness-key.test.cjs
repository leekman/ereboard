'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');

const { ptyIdFor, godPtyIdFor, isGodPtyId, GOD_ID } = loadTs('src/shared/ptyIds.ts');

test('ptyIdFor / godPtyIdFor / isGodPtyId', () => {
  assert.equal(GOD_ID, 'god');
  assert.equal(ptyIdFor('abcd1234', 'alice'), 'pty-abcd1234-alice');
  assert.equal(godPtyIdFor('abcd1234'), 'pty-abcd1234-god');
  assert.ok(isGodPtyId('pty-god'));
  assert.ok(isGodPtyId('pty-abcd1234-god'));
  assert.ok(!isGodPtyId('pty-abcd1234-alice'));
  assert.ok(!isGodPtyId('pty-abcd1234-xgod'));
});
