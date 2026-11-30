'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const loadTs = require('./load-ts.cjs');

const { floorCloseWarning } = loadTs('src/main/floorClose.ts');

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
  assert.match(src, /harnesses\.floorsOf\(rt\.home\)\.every\(\(id\) => id === ownerId\)/);
  assert.match(src, /hiveLive: lastOfHive && rt \? ptyManager\.list\(\)\.filter\(\(p\) => ptyHive\.get\(p\.id\) === rt\.home\)\.length : 0/);
  assert.match(src, /owned: ptyManager\.countByOwner\(wc\)/);
});
