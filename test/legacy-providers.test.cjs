'use strict';

// Engines removed in lot 3 (kimi, qwen, crush, pi, copilot, cursor, antigravity,
// grok) can still be named by a saved roster, team, registry or config. They
// must load without crashing, as `custom` agents that keep their own command.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'md-legacy-prov-ud-'));
const electron = require.resolve('electron');
require.cache[electron] = {
  id: electron,
  filename: electron,
  loaded: true,
  exports: { app: { getPath: () => userData } }
};

const {
  LEGACY_PROVIDERS,
  canReceiveInbox,
  inferAgentProvider,
  isHiveAwareProvider,
  migrateLegacyProvider,
  normalizeAgentProvider,
  providerPreset
} = loadTs('src/shared/agentProvider.ts');
const { readConfig, writeConfig } = loadTs('src/main/config.ts');

const REMOVED = ['kimi', 'qwen', 'crush', 'pi', 'copilot', 'cursor', 'antigravity', 'grok'];

test.after(() => fs.rmSync(userData, { recursive: true, force: true }));

test('every removed engine is a legacy id that normalizes to custom', () => {
  assert.deepEqual([...LEGACY_PROVIDERS].sort(), [...REMOVED].sort());
  for (const id of REMOVED) assert.equal(normalizeAgentProvider(id), 'custom', id);
  assert.equal(normalizeAgentProvider('claude'), 'claude');
  assert.equal(normalizeAgentProvider('nope'), undefined);
});

test('a saved agent on a removed engine loads as custom with its command line intact', () => {
  const saved = { id: 'balin', name: 'Balin', provider: 'qwen', command: 'qwen --model qwen3-coder-plus --yolo', model: 'qwen3-coder-plus' };
  const loaded = migrateLegacyProvider(saved);
  assert.equal(loaded.provider, 'custom');
  assert.equal(loaded.command, saved.command);
  assert.equal(loaded.model, saved.model);
  assert.notEqual(loaded, saved, 'the stored record is not mutated');
  // The respawn path resolves the same way from the stored pair.
  assert.equal(inferAgentProvider(saved.command, saved.provider), 'custom');
  // Current engines are untouched.
  const codex = { id: 'x', provider: 'codex', command: 'codex' };
  assert.equal(migrateLegacyProvider(codex), codex);
});

test('a registry/raw lookup on a removed engine reads the custom preset, never Claude', () => {
  for (const id of REMOVED) {
    assert.equal(providerPreset(id).id, 'custom', id);
    // No Claude-only injection, and hive mail goes through the terminal work order.
    assert.equal(isHiveAwareProvider(id), false, id);
    assert.equal(canReceiveInbox(id), false, id);
  }
});

test('a config whose god runs a removed engine falls back to Claude, and dropped keys go', () => {
  fs.writeFileSync(path.join(userData, 'config.json'), JSON.stringify({
    harnessHome: path.join(userData, 'hive'),
    godProvider: 'qwen',
    godModel: 'qwen3-coder-plus',
    integrations: [{ id: 'github', label: 'GitHub', baseUrl: 'https://api.github.com' }],
    providerBaseUrls: { opencode: 'http://127.0.0.1:11434/v1' },
    providerDefaultModels: { crush: 'openai/gpt-4o' }
  }));
  let cfg;
  assert.doesNotThrow(() => { cfg = readConfig(); });
  assert.equal(cfg.godProvider, 'claude');
  assert.equal(cfg.godModel, 'claude-opus-4-8');
  for (const k of ['integrations', 'providerBaseUrls', 'providerDefaultModels']) assert.ok(!(k in cfg), k);
  writeConfig({ maxTurns: 3 });
  const onDisk = JSON.parse(fs.readFileSync(path.join(userData, 'config.json'), 'utf8'));
  for (const k of ['integrations', 'providerBaseUrls', 'providerDefaultModels']) assert.ok(!(k in onDisk), k);
  assert.equal(onDisk.godProvider, 'claude');
});

test('the floor roster loader runs every stored agent through the mapping', () => {
  const store = fs.readFileSync(path.join(__dirname, '..', 'src', 'renderer', 'src', 'store', 'store.ts'), 'utf8');
  const start = store.indexOf('function dropLegacyFields(');
  const body = store.slice(start, store.indexOf('\n}\n', start));
  assert.match(body, /migrateLegacyProvider\(copy\)/);
});

test('a god on a current engine keeps its engine and model', () => {
  fs.writeFileSync(path.join(userData, 'config.json'), JSON.stringify({ godProvider: 'gemini', godModel: 'pro' }));
  const cfg = readConfig();
  assert.equal(cfg.godProvider, 'gemini');
  assert.equal(cfg.godModel, 'pro');
});
