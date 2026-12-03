'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const { validateHookEvent } = loadTs('src/shared/hookEvents.ts');

test('accepts valid hook event payloads', () => {
  assert.equal(validateHookEvent({
    agentId: 'balin-1',
    event: 'PreToolUse',
    tool: 'Bash',
    notificationType: 'permission',
    source: 'claude',
    message: 'Running a command',
    blocked: false
  }), true);
});

test('accepts optional agent ids and open provider event names', () => {
  assert.equal(validateHookEvent({ event: 'Stop' }), true);
  assert.equal(validateHookEvent({ agentId: 'balin-1', event: 'Unknown' }), true);
  assert.equal(validateHookEvent({ agentId: 'balin-1', event: 'FutureProviderEvent' }), true);
});

test('rejects payloads missing a valid event name', () => {
  assert.equal(validateHookEvent({ agentId: 'balin-1' }), false);
  assert.equal(validateHookEvent({ agentId: 'balin-1', event: '' }), false);
  assert.equal(validateHookEvent({ agentId: 'balin-1', event: 42 }), false);
});

test('rejects malformed optional fields', () => {
  assert.equal(validateHookEvent({ agentId: '', event: 'Stop' }), false);
  assert.equal(validateHookEvent({ agentId: 'balin-1', event: 'PreToolUse', tool: 42 }), false);
  assert.equal(validateHookEvent({ agentId: 'balin-1', event: 'Stop', blocked: 'false' }), false);
  assert.equal(validateHookEvent(null), false);
});

test('the renderer bridge shares the hook event contract', () => {
  const root = path.resolve(__dirname, '..');
  const bridge = fs.readFileSync(path.join(root, 'src/renderer/src/bridge/cth.ts'), 'utf8');

  assert.match(bridge, /HookEvent.*shared\/hookEvents|shared\/hookEvents.*HookEvent/s);
  assert.match(bridge, /payload: HookEvent/);
});
