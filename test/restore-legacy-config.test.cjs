'use strict';

/**
 * The office scene, its TV-show themes and the voice features are gone, but
 * configs written by older builds must still load: a config carrying their keys
 * reads without throwing, and the retired keys are dropped.
 */

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'md-legacy-cfg-'));
const electron = require.resolve('electron');
require.cache[electron] = {
  id: electron,
  filename: electron,
  loaded: true,
  exports: { app: { getPath: () => userData } }
};

const { readConfig } = loadTs('src/main/config.ts');

test.after(() => { fs.rmSync(userData, { recursive: true, force: true }); });

test('a config persisted with office/voice/org keys still loads and drops them', () => {
  fs.writeFileSync(path.join(userData, 'config.json'), JSON.stringify({
    tvShowOffices: true,
    officeTheme: 'dunder',
    freeflowEnabled: true,
    freeflowModel: 'whisper',
    groqApiKey: 'gsk_x',
    realtimeVoiceEnabled: true,
    realtimeIdleDisconnectMs: 1000,
    orgTrigger: { enabled: true },
    triggersMigratedV1: true,
    defaultModel: 'legacy-model'
  }));
  let cfg;
  assert.doesNotThrow(() => { cfg = readConfig(); });
  assert.equal(cfg.defaultModel, 'legacy-model');
  for (const k of ['tvShowOffices', 'officeTheme', 'freeflowEnabled', 'freeflowModel', 'groqApiKey',
    'realtimeVoiceEnabled', 'realtimeIdleDisconnectMs', 'orgTrigger']) {
    assert.equal(k in cfg, false, k);
  }
});
