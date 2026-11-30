'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { mkdtempSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
const loadTs = require('./load-ts.cjs');

const { qualify, migratePausedAgents, pausedAgentsOfHive, withAutoDeliveryPaused, rekeyPausedAgents } =
  loadTs('src/main/agentKeys.ts');

test('qualify prefixes the agent id with the hive key', () => {
  assert.equal(qualify('abc12345', 'god'), 'abc12345:god');
});

test('migratePausedAgents qualifies legacy entries, sorted and idempotent', () => {
  const once = migratePausedAgents(['god', 'abc12345:x'], 'deadbeef');
  assert.deepEqual(once, ['abc12345:x', 'deadbeef:god']);
  assert.deepEqual(migratePausedAgents(once, 'deadbeef'), once);
  assert.deepEqual(migratePausedAgents(['god', 'god'], 'deadbeef'), ['deadbeef:god']);
});

test('auto-delivery pause of god in hive A does not touch god of hive B', () => {
  const list = withAutoDeliveryPaused('aaaaaaaa', 'god', true, []);
  assert.deepEqual(pausedAgentsOfHive('aaaaaaaa', list), ['god']);
  assert.deepEqual(pausedAgentsOfHive('bbbbbbbb', list), []);
  assert.deepEqual(withAutoDeliveryPaused('aaaaaaaa', 'god', false, list), []);
});

test('rekeyPausedAgents moves one hive to its new key and leaves the others', () => {
  const list = ['aaaaaaaa:god', 'aaaaaaaa:alice', 'bbbbbbbb:god'];
  const out = rekeyPausedAgents(list, 'aaaaaaaa', 'cccccccc');
  assert.deepEqual(out, ['bbbbbbbb:god', 'cccccccc:alice', 'cccccccc:god']);
  assert.deepEqual(pausedAgentsOfHive('cccccccc', out), ['alice', 'god']);
  assert.deepEqual(pausedAgentsOfHive('aaaaaaaa', out), []);
  // Nothing of the old key: unchanged (sorted).
  assert.deepEqual(rekeyPausedAgents(['bbbbbbbb:x'], 'aaaaaaaa', 'cccccccc'), ['bbbbbbbb:x']);
  // A prefix that only looks alike is not touched.
  assert.deepEqual(rekeyPausedAgents(['aaaaaaaab:x'], 'aaaaaaaa', 'cccccccc'), ['aaaaaaaab:x']);
});

// SQLite: better-sqlite3 is built for Electron's ABI, so it may not load under
// plain Node. The test then skips; run it under Electron-as-node to exercise it:
//   ELECTRON_RUN_AS_NODE=1 node_modules/.bin/electron --test test/agent-keys.test.cjs
let PersistStore = null;
let sqliteSkip = false;
try {
  require('better-sqlite3');
  new (require('better-sqlite3'))(':memory:').close();
  ({ PersistStore } = loadTs('src/main/db.ts'));
} catch {
  sqliteSkip = 'better-sqlite3 not loadable under this Node (Electron ABI)';
}

test('command_history: legacy rows get the legacy key; hives do not see each other', { skip: sqliteSkip }, () => {
  const dir = mkdtempSync(join(tmpdir(), 'ereboard-db-'));
  const path = join(dir, 'harness.db');
  try {
    // A pre-T8 database: user_version 1, no harness column.
    const Database = require('better-sqlite3');
    const old = new Database(path);
    old.exec(`CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
      CREATE TABLE command_history (id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, cwd TEXT, text TEXT NOT NULL, ts INTEGER NOT NULL);
      INSERT INTO command_history (agent_id, cwd, text, ts) VALUES ('god', NULL, 'old one', 1), ('alice', NULL, 'old two', 2);`);
    old.pragma('user_version = 1');
    old.close();

    const store = new PersistStore(path);
    store.open();
    store.migrateCommandHistoryHarness('deadbeef');
    store.migrateCommandHistoryHarness('deadbeef'); // idempotent
    assert.deepEqual(store.listHistory('deadbeef').map((r) => [r.agentId, r.harness]).sort(), [['alice', 'deadbeef'], ['god', 'deadbeef']]);

    store.addHistory({ harness: 'aaaaaaaa', agentId: 'god', text: 'from A' });
    store.addHistory({ harness: 'bbbbbbbb', agentId: 'god', text: 'from B' });
    assert.deepEqual(store.listHistory('aaaaaaaa', 'god').map((r) => r.text), ['from A']);
    assert.deepEqual(store.listHistory('bbbbbbbb', 'god').map((r) => r.text), ['from B']);
    assert.deepEqual(store.listHistory('deadbeef', 'god').map((r) => r.text), ['old one']);
    assert.deepEqual(store.searchHistory('aaaaaaaa', 'from').map((r) => r.text), ['from A']);
    // A row added without a hive is refused rather than stored unattributed.
    store.addHistory({ harness: '', agentId: 'god', text: 'orphan' });
    assert.equal(store.searchHistory('aaaaaaaa', 'orphan').length, 0);
    // A moved hive (new key) keeps its history; the other hives are untouched.
    store.rekeyHistory('aaaaaaaa', 'cccccccc');
    assert.deepEqual(store.listHistory('cccccccc', 'god').map((r) => r.text), ['from A']);
    assert.equal(store.listHistory('aaaaaaaa').length, 0);
    assert.deepEqual(store.listHistory('bbbbbbbb', 'god').map((r) => r.text), ['from B']);
    store.close();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// ─── Telemetry keyed by the `hive.key` resource attribute ────────────────────

const { TelemetryCollector } = loadTs('src/main/telemetry.ts');

function usageBatch(agentId, hiveKey, sessionId, output) {
  const resource = [{ key: 'agent.id', value: { stringValue: agentId } }];
  if (hiveKey) resource.push({ key: 'hive.key', value: { stringValue: hiveKey } });
  return {
    resourceMetrics: [{
      resource: { attributes: resource },
      scopeMetrics: [{ metrics: [{ name: 'claude_code.token.usage', sum: { dataPoints: [{
        asInt: String(output),
        attributes: [
          { key: 'session.id', value: { stringValue: sessionId } },
          { key: 'type', value: { stringValue: 'output' } }
        ]
      }] } }] }]
    }]
  };
}

async function post(endpoint, path, body) {
  const r = await fetch(`${endpoint}${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  await r.text();
}

test('telemetry: two hives with the same agent id keep separate usage, events carry the hive key', async (t) => {
  const events = [];
  const c = new TelemetryCollector({ port: 0, emit: (_ch, p) => events.push(p) });
  await c.start();
  t.after(() => c.stop());
  await post(c.endpoint(), '/v1/metrics', usageBatch('god', 'aaaaaaaa', 's-a', 100));
  await post(c.endpoint(), '/v1/metrics', usageBatch('god', 'bbbbbbbb', 's-b', 7));

  assert.equal(c.getAgentUsage('god', 'aaaaaaaa').output, 100);
  assert.equal(c.getAgentUsage('god', 'bbbbbbbb').output, 7);
  assert.equal(c.getAgentUsage('god', 'aaaaaaaa').agentId, 'god');
  assert.deepEqual(events.map((e) => e.hiveKey).sort(), ['aaaaaaaa', 'bbbbbbbb']);

  const snapA = c.snapshot('aaaaaaaa');
  assert.deepEqual(snapA.usage.map((u) => u.output), [100]);
  c.forgetAgent('god', 'aaaaaaaa');
  assert.equal(c.getAgentUsage('god', 'bbbbbbbb').output, 7);
  assert.equal(c.getAgentUsage('god', 'aaaaaaaa'), null);
});

test('telemetry: an agent without hive.key keeps the legacy bare-id bucket', async (t) => {
  const events = [];
  const c = new TelemetryCollector({ port: 0, emit: (_ch, p) => events.push(p) });
  await c.start();
  t.after(() => c.stop());
  await post(c.endpoint(), '/v1/metrics', usageBatch('old', undefined, 's-old', 5));
  assert.equal(c.getAgentUsage('old').output, 5);
  assert.equal(c.getAgentUsage('old', 'aaaaaaaa').output, 5); // legacy fallback
  assert.equal(events[0].hiveKey, undefined);
});
