'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');

const loadTs = require('./load-ts.cjs');
const { unintegrated } = loadTs('src/renderer/src/components/missionFlow.ts');

test('unintegrated keeps unmerged, dirty and unknown only', () => {
  const e = (state, name) => ({ path: `/w/${name}`, name, branch: name, state, aheadCount: 1, dirtyCount: 2 });
  const out = unintegrated([e('safe', 'a'), e('unmerged', 'b'), e('dirty', 'c'), e('unknown', 'd')]);
  assert.deepEqual(out.map((x) => x.name), ['b', 'c', 'd']);
  assert.deepEqual(out[0], { name: 'b', branch: 'b', aheadCount: 1, dirtyCount: 2 });
});
