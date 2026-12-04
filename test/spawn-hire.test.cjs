'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');

const { hireCommandFor, buildAgentRecord, hireAgentId } = loadTs('src/renderer/src/store/hireRecord.ts');

const base = {
  id: 'a-1', name: ' Gimli ', accent: 'mint', projectCwd: '/repo/packages/web', spawnedCwd: '/wt/web-1',
  ptyId: 'p1', command: ' claude ', provider: 'claude', floorRepo: '/repo', pickedCwd: '/repo/packages/web'
};

test('hireCommandFor appends validated flags', () => {
  const cmd = hireCommandFor({ defaultCommand: 'claude' }, { spec: 'ereboard/hire@1', name: 'x', model: 'm', commandFlags: ['--verbose'] });
  assert.ok(cmd.endsWith(' --verbose'), cmd);
});

test('hireAgentId unique differs for same name and instant, keeps the prefix', () => {
  const a = hireAgentId('Ori', 36, true);
  const b = hireAgentId('Ori', 36, true);
  assert.notEqual(a, b);
  assert.ok(a.startsWith('ori-10') && b.startsWith('ori-10'));
});

test('hireAgentId slugifies the name', () => {
  assert.equal(hireAgentId('Bifur Ébène', 36), 'bifur-ebene-10');
});

test('buildAgentRecord mirrors the modal', () => {
  const a = buildAgentRecord({ ...base, worktreePath: '/wt/web-1' });
  assert.equal(a.cwd, '/wt/web-1');
  assert.equal(a.project, 'web');
  assert.equal(a.worktreePath, '/wt/web-1');
  assert.equal(a.status, 'idle');
  assert.equal(a.action, 'starting up');
  assert.equal(a.workdir, 'packages/web');
  assert.equal(a.name, 'Gimli');
  assert.equal(a.command, 'claude');
  assert.equal(a.description, 'a fresh harness');
});

test('buildAgentRecord marks a missing resume session', () => {
  assert.equal(buildAgentRecord({ ...base, resumeNotFound: true }).action, 'session not found — fresh start');
});
