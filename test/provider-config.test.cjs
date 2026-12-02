'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');

const {
  AGENT_PROVIDER_PRESETS,
  inferAgentProvider,
  isAgentProvider,
  providerPreset
} = loadTs('src/shared/agentProvider.ts');
const {
  buildSpawnCommand,
  decodeProviderModel,
  encodeProviderModel,
  modelProvidersForAgent,
  modelsForProvider,
} = loadTs('src/renderer/src/store/config.ts');

const autoConfig = { defaultCommand: 'claude', autoMode: true };

test('Gemini CLI has hooks, interactive seeding, resume, and current yolo mode', () => {
  assert.equal(isAgentProvider('gemini'), true);
  assert.equal(inferAgentProvider('/usr/local/bin/gemini --model pro'), 'gemini');
  const preset = providerPreset('gemini');
  assert.equal(preset.defaultCommand, 'gemini');
  assert.equal(preset.autoFlag, '--approval-mode=yolo');
  assert.equal(preset.supportsModel, true);
  assert.equal(preset.canReceiveInbox, true);
  assert.deepEqual(preset.bridge, { kind: 'hooks', shim: 'gemini' });
  assert.equal(preset.initialPromptFlag, '-i');
  assert.equal(preset.resumeFlag, '--resume');
  assert.equal(preset.installCommand, 'npm install -g @google/gemini-cli');
});

test('every non-hive-aware inbox provider declares exactly one bootstrap delivery path', () => {
  for (const preset of AGENT_PROVIDER_PRESETS) {
    if (preset.hiveAware || !preset.canReceiveInbox) continue;

    const deliveries = [
      typeof preset.initialPromptFlag === 'string' && preset.initialPromptFlag.length > 0,
      preset.positionalInitialPrompt === true,
      preset.seedDelivery !== undefined
    ].filter(Boolean).length;

    assert.equal(
      deliveries,
      1,
      `${preset.id} can receive hive inbox but declares ${deliveries} bootstrap delivery paths`
    );
  }
});

test('provider commands use matching models and equivalent bypass modes', () => {
  assert.equal(
    buildSpawnCommand(autoConfig, 'claude-sonnet-5', 'claude'),
    'claude --model claude-sonnet-5 --permission-mode bypassPermissions'
  );
  assert.equal(
    buildSpawnCommand(autoConfig, 'gpt-5.6-sol', 'codex'),
    'codex --model gpt-5.6-sol -a never -s workspace-write'
  );
  assert.equal(
    buildSpawnCommand(autoConfig, 'pro', 'gemini'),
    'gemini --model pro --approval-mode=yolo'
  );
});

test('model picker options stay provider-specific', () => {
  assert.equal(
    modelsForProvider('claude').find((model) => model.id === 'claude-opus-5')?.label,
    'Opus 5 · 1M'
  );
  assert.deepEqual(
    modelsForProvider('codex').map((model) => model.id),
    [
      undefined,
      'gpt-6-astra',
      'gpt-6.1-sol',
      'gpt-6-sol',
      'gpt-5.6-sol',
      'gpt-6.1-terra',
      'gpt-6-terra',
      'gpt-5.6-terra',
      'gpt-6-luna',
      'gpt-5.6-luna'
    ]
  );
  assert.deepEqual(
    modelsForProvider('gemini').map((model) => model.id),
    [
      undefined,
      'auto',
      'pro',
      'flash',
      'flash-lite'
    ]
  );
  assert.deepEqual(modelsForProvider('custom'), []);
});

test('Command Center model choices round-trip provider and model', () => {
  const encoded = encodeProviderModel('opencode', 'anthropic/claude-sonnet-4-5');
  assert.deepEqual(
    decodeProviderModel(encoded),
    { provider: 'opencode', model: 'anthropic/claude-sonnet-4-5' }
  );
  assert.deepEqual(
    decodeProviderModel(encodeProviderModel('gemini')),
    { provider: 'gemini', model: undefined }
  );
  assert.equal(decodeProviderModel('unknown:model'), null);
  // A removed engine is not a picker choice any more.
  assert.equal(decodeProviderModel('kimi:'), null);
});

test('God only sees providers that can drain hive inbox messages', () => {
  // God-eligible = supportsModel && canReceiveInbox: custom is excluded (no
  // model picker, no inbox drain path).
  assert.deepEqual(
    modelProvidersForAgent(true).map((preset) => preset.id),
    ['claude', 'codex', 'gemini', 'opencode']
  );
  assert.deepEqual(
    modelProvidersForAgent(false).map((preset) => preset.id),
    ['claude', 'codex', 'gemini', 'opencode']
  );
});
