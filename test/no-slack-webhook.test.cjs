'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const root = path.join(__dirname, '..');
const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'md-noslack-ud-'));
const electron = require.resolve('electron');
require.cache[electron] = {
  id: electron,
  filename: electron,
  loaded: true,
  exports: { app: { getPath: () => userData } }
};
const { readConfig, writeConfig } = loadTs('src/main/config.ts');

test.after(() => fs.rmSync(userData, { recursive: true, force: true }));

test('slack is gone from main, preload and build', () => {
  for (const f of ['src/main/index.ts', 'src/preload/index.ts', 'electron-builder.yml', 'electron.vite.config.ts']) {
    assert.doesNotMatch(fs.readFileSync(path.join(root, f), 'utf8'), /slack/i, f);
  }
  for (const f of ['src/main/slack.ts', 'src/main/slack-trigger.cjs', 'resources/md-slack-reply.cjs']) {
    assert.ok(!fs.existsSync(path.join(root, f)), `${f} must be deleted`);
  }
});

test('a config carrying legacy slack keys still loads', () => {
  const home = path.join(userData, 'my-hive');
  fs.writeFileSync(path.join(userData, 'config.json'), JSON.stringify({
    harnessHome: home,
    slackEnabled: true,
    slackSigningSecret: 's3cret',
    slackBotToken: 'xoxb-1',
    slackChannelId: 'C1',
    slackPort: 3847,
    slackProactivePosting: true
  }));
  let cfg;
  assert.doesNotThrow(() => { cfg = readConfig(); });
  assert.equal(cfg.harnessHome, home);
  writeConfig({ maxTurns: 3 });
  const onDisk = JSON.parse(fs.readFileSync(path.join(userData, 'config.json'), 'utf8'));
  assert.equal(onDisk.harnessHome, home);
  assert.ok(!Object.keys(onDisk).some((k) => k.startsWith('slack')));
});

test('webhooks and trigger history are gone', () => {
  for (const f of ['src/main/index.ts', 'src/preload/index.ts']) {
    assert.doesNotMatch(fs.readFileSync(path.join(root, f), 'utf8'), /webhook/i, f);
  }
  for (const f of [
    'src/main/webhook.ts',
    'src/main/triggerHistory.ts',
    'test/webhook-endpoints.test.cjs',
    'src/renderer/src/components/triggers/WebhooksSection.tsx',
    'src/renderer/src/components/triggers/TriggerHistoryTab.tsx'
  ]) {
    assert.ok(!fs.existsSync(path.join(root, f)), `${f} must be deleted`);
  }
});

test('a config carrying legacy webhook keys still loads and drops them on write', () => {
  const home = path.join(userData, 'my-hive-2');
  fs.writeFileSync(path.join(userData, 'config.json'), JSON.stringify({
    harnessHome: home,
    webhookEnabled: true,
    webhookSecret: 's3cret',
    webhookPort: 3849,
    webhookTriggers: [{ id: 'a', name: 'A', secret: 'x', enabled: true }]
  }));
  let cfg;
  assert.doesNotThrow(() => { cfg = readConfig(); });
  assert.equal(cfg.harnessHome, home);
  assert.ok(!Object.keys(cfg).some((k) => k.startsWith('webhook')));
  writeConfig({ maxTurns: 3 });
  const onDisk = JSON.parse(fs.readFileSync(path.join(userData, 'config.json'), 'utf8'));
  assert.equal(onDisk.harnessHome, home);
  assert.ok(!Object.keys(onDisk).some((k) => k.startsWith('webhook')));
});

test('a config.json that is null or not an object does not crash readConfig', () => {
  for (const raw of ['null', '42', '"x"', '[]']) {
    fs.writeFileSync(path.join(userData, 'config.json'), raw);
    assert.doesNotThrow(() => readConfig(), raw);
    assert.equal(readConfig().onboardingComplete, false);
  }
});

test('spending caps are gone from main and preload', () => {
  for (const f of ['src/main/config.ts', 'src/main/index.ts', 'src/preload/index.ts']) {
    assert.doesNotMatch(fs.readFileSync(path.join(root, f), 'utf8'), /costCapUsd|costCapTokens|agentTokenCap/, f);
  }
  assert.ok(!fs.existsSync(path.join(root, 'test/agent-token-cap.test.cjs')), 'agent-token-cap test must be deleted');
});

test('a config carrying legacy spending caps still loads and drops them on write', () => {
  const home = path.join(userData, 'my-hive-3');
  fs.writeFileSync(path.join(userData, 'config.json'), JSON.stringify({
    harnessHome: home,
    costCapUsd: 5,
    costCapTokens: 4000000,
    agentTokenCaps: { balin: 2000000 },
    circuitBreaker: { enabled: true, hardStop: false, tokenVelocityPerMin: 200000 }
  }));
  let cfg;
  assert.doesNotThrow(() => { cfg = readConfig(); });
  assert.equal(cfg.harnessHome, home);
  for (const k of ['costCapUsd', 'costCapTokens', 'agentTokenCaps', 'circuitBreaker']) assert.ok(!(k in cfg), k);
  writeConfig({ maxTurns: 3 });
  const onDisk = JSON.parse(fs.readFileSync(path.join(userData, 'config.json'), 'utf8'));
  assert.equal(onDisk.harnessHome, home);
  for (const k of ['costCapUsd', 'costCapTokens', 'agentTokenCaps', 'circuitBreaker']) assert.ok(!(k in onDisk), k);
});
