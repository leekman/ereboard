'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');
const { serializeLayout, planRestore, parseLayout } = loadTs('src/main/floorLayout.ts');

const A = '/r/a', B = '/r/b', C = '/r/c';
const all = () => true;

test('serialize drops null tabs and fixes active', () => {
  const l = serializeLayout([{ repos: [A, null, B], activeIndex: 1, hasPrimary: true, primaryIndex: 2 }]);
  assert.deepEqual(l, { windows: [{ repos: [A, B], active: 0 }], primary: { window: 0, tab: 1 } });
});
test('serialize omits empty hosts, primary host first', () => {
  const l = serializeLayout([
    { repos: [null], activeIndex: 0, hasPrimary: false, primaryIndex: 0 },
    { repos: [A], activeIndex: 0, hasPrimary: false, primaryIndex: 0 },
    { repos: [B, C], activeIndex: 1, hasPrimary: true, primaryIndex: 1 },
  ]);
  assert.deepEqual(l, {
    windows: [{ repos: [B, C], active: 1 }, { repos: [A], active: 0 }],
    primary: { window: 0, tab: 1 },
  });
});
test('serialize: primary without repo gives null', () => {
  const l = serializeLayout([{ repos: [A, null], activeIndex: 0, hasPrimary: true, primaryIndex: 1 }]);
  assert.equal(l.primary, null);
});
test('serialize: [A, null] equals [A]', () => {
  const h = (repos) => serializeLayout([{ repos, activeIndex: 0, hasPrimary: true, primaryIndex: 0 }]);
  assert.deepEqual(h([A, null]), h([A]));
});
test('planRestore falls back to openFloors', () => {
  assert.deepEqual(planRestore(undefined, [A, B], all), {
    windows: [{ repos: [A], active: 0 }, { repos: [B], active: 0 }],
    primary: { window: 0, tab: 0 },
  });
  assert.deepEqual(planRestore(undefined, [], all), { windows: [], primary: null });
});
test('planRestore filters missing repos and bounds active', () => {
  const layout = { windows: [{ repos: [A, B], active: 1 }, { repos: [C], active: 0 }], primary: { window: 1, tab: 0 } };
  assert.deepEqual(planRestore(layout, [A, B, C], (p) => p !== B), {
    windows: [{ repos: [A], active: 0 }, { repos: [C], active: 0 }],
    primary: { window: 1, tab: 0 },
  });
});
test('planRestore dedups, first occurrence wins', () => {
  const layout = { windows: [{ repos: [A], active: 0 }, { repos: [A, B], active: 0 }], primary: null };
  assert.deepEqual(planRestore(layout, [], all).windows, [
    { repos: [A], active: 0 }, { repos: [B], active: 0 },
  ]);
});
test('planRestore appends openFloors missing from layout', () => {
  const layout = { windows: [{ repos: [A], active: 0 }], primary: { window: 0, tab: 0 } };
  assert.deepEqual(planRestore(layout, [A, B], all).windows, [
    { repos: [A], active: 0 }, { repos: [B], active: 0 },
  ]);
});
test('planRestore invalid layout falls back', () => {
  assert.equal(planRestore({ windows: 'x' }, [A], all).windows.length, 1);
  assert.equal(parseLayout({ windows: [{ repos: ['rel'], active: 0 }], primary: null }), null);
});
test('planRestore: vanished primary repo falls back to {0,0}', () => {
  const layout = { windows: [{ repos: [A], active: 0 }, { repos: [B], active: 0 }], primary: { window: 0, tab: 0 } };
  assert.deepEqual(planRestore(layout, [], (p) => p !== A).primary, { window: 0, tab: 0 });
});
test('planRestore: empty layout plus openFloors gives primary {0,0}', () => {
  const r = planRestore({ windows: [], primary: null }, [A], all);
  assert.deepEqual(r, { windows: [{ repos: [A], active: 0 }], primary: { window: 0, tab: 0 } });
});
test('planRestore: active and primary shift after filtering', () => {
  const layout = { windows: [{ repos: [A, B, C], active: 2 }], primary: { window: 0, tab: 2 } };
  const r = planRestore(layout, [], (p) => p !== A);
  assert.deepEqual(r, { windows: [{ repos: [B, C], active: 1 }], primary: { window: 0, tab: 1 } });
});
