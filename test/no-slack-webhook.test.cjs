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
  for (const f of ['src/main/index.ts', 'src/preload/index.ts', 'electron-builder.yml', 'tools/copy-main-assets.cjs']) {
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
