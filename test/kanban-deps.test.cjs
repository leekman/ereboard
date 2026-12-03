'use strict';
const test = require('node:test');
const assert = require('node:assert');
const loadTs = require('./load-ts.cjs');
const { waitingOn, parseTasks } = loadTs('src/renderer/src/components/taskLedgerView.ts');

test('waitingOn lists unfinished and unknown deps of a todo card', () => {
  const all = [
    { id: 'T1', status: 'done', dependsOn: [] },
    { id: 'T2', status: 'doing', dependsOn: [] },
    { id: 'T3', status: 'todo', dependsOn: ['T1', 'T2', 'T9'] }
  ];
  assert.deepEqual(waitingOn(all[2], all), ['T2', 'T9']);
  assert.deepEqual(waitingOn({ ...all[2], status: 'doing' }, all), []);
});
test('parseTasks keeps a complete planRef and drops a partial one', () => {
  const [a, b] = parseTasks({ tasks: [
    { id: 'a', planRef: { poId: 'po-web-1a2b3c', slug: '2026-12-03-x', taskId: 'T1' } },
    { id: 'b', planRef: { slug: 'x' } }
  ] });
  assert.equal(a.planRef.taskId, 'T1');
  assert.equal(b.planRef, undefined);
});
