'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');

const loadTs = require('./load-ts.cjs');
const { leastUsedAccent } = loadTs('src/shared/agentAccent.ts');

test('leastUsedAccent: first colour when nobody is there', () => {
  assert.equal(leastUsedAccent([]), 'coral');
});

test('leastUsedAccent: a company of six gets six colours', () => {
  const taken = [];
  for (let i = 0; i < 6; i++) taken.push(leastUsedAccent(taken));
  assert.deepEqual([...taken].sort(), ['coral', 'lemon', 'lilac', 'mint', 'peach', 'sky']);
});

test('leastUsedAccent: picks the least worn colour, ignores unknown ones', () => {
  assert.equal(leastUsedAccent(['coral', 'mint', 'sky', 'lemon', 'lilac', 'bogus', undefined]), 'peach');
  assert.equal(leastUsedAccent(['coral', 'coral', 'mint', 'sky', 'lemon', 'lilac', 'peach']), 'mint');
});
