'use strict';

// Guard: the Slack bridge, the webhook triggers and the spending caps were
// removed. Nothing in the shipped trees may bring them back. The Electron main
// and preload are gone; the remaining trees are the renderer, the shared types
// and the Rust backend. Reading legacy keys out of an old config.json (and
// dropping them on write) is the Rust config's job and is tested there.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..');

function walk(dir, exts) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) return walk(p, exts);
    return exts.some((x) => e.name.endsWith(x)) ? [p] : [];
  });
}

const rel = (p) => path.relative(root, p);

/** Renderer and shared sources, whole. */
function frontendSources() {
  return [
    ...walk(path.join(root, 'src/renderer'), ['.ts', '.tsx', '.html', '.json', '.css']),
    ...walk(path.join(root, 'src/shared'), ['.ts', '.json'])
  ].map((f) => ({ file: rel(f), text: fs.readFileSync(f, 'utf8') }));
}

/** Rust backend sources without their tests: `tests/` folders are skipped and
 *  a file stops at its top-level `#[cfg(test)]` module. The line that drops
 *  legacy `slack*` / `webhook*` keys from an old config is allowed. */
function rustSources() {
  return ['rust/core/src', 'rust/app/src']
    .flatMap((d) => walk(path.join(root, d), ['.rs']))
    .filter((f) => !f.split(path.sep).includes('tests'))
    .map((f) => {
      const lines = fs.readFileSync(f, 'utf8').split('\n');
      const cut = lines.findIndex((l) => /^#\[cfg\(test\)\]/.test(l));
      const kept = (cut >= 0 ? lines.slice(0, cut) : lines)
        .filter((l) => !/starts_with\("(slack|webhook)"\)/.test(l));
      return { file: rel(f), text: kept.join('\n') };
    });
}

function buildConfigs() {
  return [
    'rust/app/tauri.conf.json',
    'rust/Cargo.toml',
    'rust/core/Cargo.toml',
    'rust/app/Cargo.toml',
    'package.json'
  ]
    .filter((f) => fs.existsSync(path.join(root, f)))
    .map((f) => ({ file: f, text: fs.readFileSync(path.join(root, f), 'utf8') }));
}

const everything = () => [...frontendSources(), ...rustSources(), ...buildConfigs()];

test('the guard actually reads the remaining trees', () => {
  assert.ok(frontendSources().length > 50, 'renderer + shared sources found');
  assert.ok(rustSources().length > 20, 'rust backend sources found');
});

test('slack is gone from the renderer, shared, the Rust backend and the build', () => {
  for (const { file, text } of everything()) assert.doesNotMatch(text, /slack/i, file);
  for (const f of ['src/main/slack.ts', 'src/main/slack-trigger.cjs', 'resources/md-slack-reply.cjs']) {
    assert.ok(!fs.existsSync(path.join(root, f)), `${f} must be deleted`);
  }
});

test('webhooks and trigger history are gone', () => {
  for (const { file, text } of everything()) assert.doesNotMatch(text, /webhook/i, file);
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

test('spending caps are gone', () => {
  for (const { file, text } of everything()) {
    assert.doesNotMatch(text, /costCapUsd|costCapTokens|agentTokenCap/, file);
  }
  assert.ok(!fs.existsSync(path.join(root, 'test/agent-token-cap.test.cjs')), 'agent-token-cap test must be deleted');
});
