'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');

const loadTs = require('./load-ts.cjs');
const { poCardState } = loadTs('src/renderer/src/po/poCardState.ts');

test('poCardState', () => {
  assert.equal(poCardState({ floorRepo: null, hiveReady: true }), 'unavailable');
  assert.equal(poCardState({ floorRepo: '/r', hiveReady: false }), 'unavailable');
  assert.equal(poCardState({ floorRepo: '/r', hiveReady: false, agent: { ptyId: 'p' } }), 'running');
  assert.equal(poCardState({ floorRepo: '/r', hiveReady: true }), 'stopped');
  assert.equal(poCardState({ floorRepo: '/r', hiveReady: true, agent: {} }), 'stopped');
  assert.equal(poCardState({ floorRepo: '/r', hiveReady: true, agent: { ptyId: 'p' } }), 'running');
});
