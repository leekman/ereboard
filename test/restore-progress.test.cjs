'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');

const loadTs = require('./load-ts.cjs');
const { startProgress, markEntry, finishProgress, progressCounts, shortRestoreError } =
  loadTs('src/renderer/src/hooks/restoreProgress.ts');

const team = [{ id: 'a', name: 'Alice' }, { id: 'b', name: 'Bob' }, { id: 'c', name: 'Cleo' }];

test('startProgress: every agent starts running, run not finished', () => {
  const p = startProgress(team);
  assert.deepEqual(p.entries.map((e) => e.status), ['running', 'running', 'running']);
  assert.equal(p.finished, false);
  assert.deepEqual(progressCounts(p), { total: 3, settled: 0, failed: 0 });
});

test('markEntry: settles one agent, keeps the error, returns a new object', () => {
  const p0 = startProgress(team);
  const p1 = markEntry(markEntry(p0, 'a', 'done'), 'b', 'failed', 'boom');
  assert.notEqual(p1, p0);
  assert.equal(p0.entries[0].status, 'running');
  assert.deepEqual(p1.entries.map((e) => [e.status, e.error]), [['done', undefined], ['failed', 'boom'], ['running', undefined]]);
  assert.deepEqual(progressCounts(p1), { total: 3, settled: 2, failed: 1 });
});

test('finishProgress: marks the run finished, keeps the entries', () => {
  const p = finishProgress(markEntry(startProgress(team.slice(0, 1)), 'a', 'already'));
  assert.equal(p.finished, true);
  assert.deepEqual(progressCounts(p), { total: 1, settled: 1, failed: 0 });
});

test('shortRestoreError: a missing cwd keeps only the end of the path', () => {
  assert.equal(
    shortRestoreError('cwd does not exist: /Users/v/ereboard/g/worktrees/x-1/packages/sdk/php'),
    'folder not found (…/sdk/php)'
  );
  assert.equal(shortRestoreError('spawn failed'), 'spawn failed');
  assert.equal(shortRestoreError('x'.repeat(200)).length, 138);
});
