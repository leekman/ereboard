'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const loadTs = require('./load-ts.cjs');

const { floorCloseWarning, hostCloseWarning } = loadTs('src/main/floorClose.ts');

test('no terminal at stake: no dialog', () => {
  assert.equal(floorCloseWarning({ owned: 0, lastOfHive: false, hiveLive: 3 }), null);
  assert.equal(floorCloseWarning({ owned: 0, lastOfHive: true, hiveLive: 0 }), null);
});

test('a floor with other floors in its hive: its own terminals, others keep running', () => {
  const w = floorCloseWarning({ owned: 2, lastOfHive: false, hiveLive: 5 });
  assert.match(w.message, /2 running terminals on it/);
  assert.equal(w.detail, 'Other floors keep running.');
});

test('the last floor of a hive with live agents (god only included) warns the hive stops', () => {
  const w = floorCloseWarning({ owned: 0, lastOfHive: true, hiveLive: 1 });
  assert.ok(w, 'shown even when the floor owns no terminal (the shared god)');
  assert.match(w.message, /last floor of its hive: 1 running terminal will be stopped/);
  assert.match(w.detail, /orchestrator and agents will stop/);
  assert.doesNotMatch(w.detail, /keep running/);
});

test('the close handler feeds the hive state to floorCloseWarning', () => {
  const src = readFileSync('src/main/index.ts', 'utf8');
  assert.match(src, /harnesses\.floorsOf\(rt\.home\)\.every\(\(id\) => id === ownerId \|\| isFloorLeaving\(id\)\)/);
  assert.match(src, /hiveLive: lastOfHive && rt \? hiveLiveCount\(rt\.home\) : 0/);
  assert.match(src, /function hiveLiveCount\(home: string\): number \{\s*return ptyManager\.list\(\)\.filter\(\(p\) => ptyHive\.get\(p\.id\) === home\)\.length;/);
  assert.match(src, /owned: ptyManager\.countByOwner\(wc\)/);
});

test('host close: only hives with no floor elsewhere stop', () => {
  const w = hostCloseWarning({
    floors: [{ owned: 1, hiveKey: 'a' }, { owned: 0, hiveKey: 'b' }],
    hiveFloorsElsewhere: (k) => (k === 'a' ? 0 : 1),
    hiveLive: (k) => (k === 'a' ? 3 : 7)
  });
  assert.match(w.message, /2 floors in this window/);
  assert.match(w.message, /1 running terminal on them/);
  assert.match(w.message, /1 hive will stop \(3 running terminals\)/);
});

test('host close: no terminal and all hives live elsewhere: no dialog', () => {
  assert.equal(
    hostCloseWarning({
      floors: [{ owned: 0, hiveKey: 'a' }, { owned: 0, hiveKey: 'b' }],
      hiveFloorsElsewhere: () => 1,
      hiveLive: () => 4
    }),
    null
  );
  assert.equal(
    hostCloseWarning({ floors: [{ owned: 0, hiveKey: 'a' }], hiveFloorsElsewhere: () => 0, hiveLive: () => 0 }),
    null
  );
});

test('host close: floors without a hive are ignored for hives', () => {
  const w = hostCloseWarning({
    floors: [{ owned: 2, hiveKey: null }, { owned: 0, hiveKey: null }],
    hiveFloorsElsewhere: () => 0,
    hiveLive: () => 9
  });
  assert.match(w.message, /2 running terminals/);
  assert.doesNotMatch(w.message, /hive/);
});

test('host close: two floors of the same hive count one hive', () => {
  const w = hostCloseWarning({
    floors: [{ owned: 0, hiveKey: 'a' }, { owned: 1, hiveKey: 'a' }],
    hiveFloorsElsewhere: () => 0,
    hiveLive: () => 5
  });
  assert.match(w.message, /1 hive will stop \(5 running terminals\)/);
});

test('host close: only hive terminals at stake: no « 0 running terminals » clause', () => {
  const w = hostCloseWarning({
    floors: [{ owned: 0, hiveKey: 'a' }, { owned: 0, hiveKey: 'a' }],
    hiveFloorsElsewhere: () => 0,
    hiveLive: () => 4
  });
  assert.equal(w.message, 'Close this window? 2 floors in this window. 1 hive will stop (4 running terminals).');
  assert.doesNotMatch(w.message, /0 running terminals/);
});
