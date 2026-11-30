'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const ts = require('typescript');

const out = fs.mkdtempSync(path.join(os.tmpdir(), 'missions-per-hive-'));
const src = fs.readFileSync(path.join(__dirname, '..', 'src', 'main', 'missionTargets.ts'), 'utf8');
fs.writeFileSync(
  path.join(out, 'missionTargets.js'),
  ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 } }).outputText
);
const { missionTargets, planLastRunMigration } = require(path.join(out, 'missionTargets.js'));

const rts = [
  { key: 'aaaa', godId: 'god', agentIds: ['alice'] },
  { key: 'bbbb', godId: null, agentIds: ['alice', 'carl'] }
];

test("'god' only reaches runtimes that have an orchestrator", () => {
  assert.deepStrictEqual(missionTargets('god', rts), [{ key: 'aaaa', agentId: 'god' }]);
});
test("empty and 'human' behave like 'god'", () => {
  assert.deepStrictEqual(missionTargets('', rts), [{ key: 'aaaa', agentId: 'god' }]);
  assert.deepStrictEqual(missionTargets('human', rts), [{ key: 'aaaa', agentId: 'god' }]);
});
test('an agent id reaches every runtime that has it', () => {
  assert.deepStrictEqual(missionTargets('alice', rts), [
    { key: 'aaaa', agentId: 'alice' },
    { key: 'bbbb', agentId: 'alice' }
  ]);
});
test('an unknown agent yields no target', () => {
  assert.deepStrictEqual(missionTargets('bob', rts), []);
});

test('legacy lastRun is copied under the configured hive key then deleted', () => {
  const plan = planLastRunMigration({ legacy: { compact: 5 }, homeKey: 'aaaa', existing: undefined });
  assert.deepStrictEqual(plan, { copyTo: { compact: 5 }, deleteLegacy: true });
});
test('an existing per-hive value is not overwritten', () => {
  const plan = planLastRunMigration({ legacy: { compact: 5 }, homeKey: 'aaaa', existing: { compact: 9 } });
  assert.deepStrictEqual(plan, { copyTo: null, deleteLegacy: true });
});
test('no harnessHome: nothing is copied or deleted', () => {
  assert.deepStrictEqual(planLastRunMigration({ legacy: { compact: 5 }, homeKey: null, existing: undefined }), { copyTo: null, deleteLegacy: false });
});
test('no legacy value: nothing to do (idempotent)', () => {
  assert.deepStrictEqual(planLastRunMigration({ legacy: undefined, homeKey: 'aaaa', existing: undefined }), { copyTo: null, deleteLegacy: false });
});
