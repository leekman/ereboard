'use strict';

/**
 * Every agent dir carries a .gitignore that keeps the hive's git repo from
 * versioning noise — above all `.codex/`, a Codex worker's private CODEX_HOME
 * (PR #128: 7.5GB of .git from versioned Codex transcripts). hive.ts writes it
 * when an agent spawns; pin both the list and that write.
 */
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

test('AGENT_GITIGNORE_LINES keeps Codex homes out of the hive repo', () => {
  const src = fs.readFileSync(path.join(__dirname, '..', 'src/main/hive.ts'), 'utf8');
  const m = src.match(/const AGENT_GITIGNORE_LINES = (\[[^\]]*\]);/);
  assert.ok(m, 'AGENT_GITIGNORE_LINES not found in hive.ts');
  const lines = JSON.parse(m[1].replace(/'/g, '"'));
  assert.ok(lines.includes('.codex/'), 'Codex homes must stay out of the index');
});

test('a spawned agent gets the .gitignore', async (t) => {
  const { HiveManager } = loadTs('src/main/hive.ts');
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'md-agent-gitignore-'));
  t.after(() => fs.rmSync(home, { recursive: true, force: true }));
  const hive = new HiveManager(() => home);
  await hive.ensureAgent({ id: 'w-1', name: 'Worker', provider: 'claude', cwd: home });
  const ignore = fs.readFileSync(path.join(home, 'hive', 'agents', 'w-1', '.gitignore'), 'utf8');
  for (const line of ['settings.json', 'cursor.json', 'inbox/', 'outbox/', '.codex/']) {
    assert.ok(ignore.split('\n').includes(line), `missing ${line}`);
  }
});
