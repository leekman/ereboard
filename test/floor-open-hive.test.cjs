'use strict';

// Renderer side of opening a floor in a hive. The decision itself and the IPC
// wiring moved to the Rust backend (rust/app).

const test = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');

test('a floor whose hive failed to start can read why and pick again', () => {
  const app = readFileSync('src/renderer/src/App.tsx', 'utf8');
  assert.match(app, /window\.cth\.floorHiveError\(\)/);
  assert.match(app, /window\.cth\.releaseFloor\(\)/);
});

test('HivePicker hides the other running hives and always confirms', () => {
  const src = readFileSync('src/renderer/src/components/HivePicker.tsx', 'utf8');
  assert.match(src, /!running\.includes\(h\)/);
  assert.match(src, /if \(!confirmed\) \{ setConfirming\(path\); return; \}/);
  assert.match(src, /t\('floor\.hiveFreshNote'\)/);
  assert.doesNotMatch(src, /'opening…'|'switch →'/);
});

test('FloorRepoPicker asks which hive and drops the old switch confirmation', () => {
  const src = readFileSync('src/renderer/src/components/FloorRepoPicker.tsx', 'utf8');
  assert.match(src, /res\.chooseHive/);
  assert.match(src, /choose\(askHive\.path, 'own'\)/, 'own hive is an explicit choice');
  assert.match(src, /chooseFloorRepo\(path, hive \? \{ hive \} : undefined\)/);
  assert.doesNotMatch(src, /switchConfirm|switchHarness|confirmSwitch/);
  const en = require('../src/renderer/src/i18n/locales/en.json');
  assert.equal(en.floor.switchConfirm, undefined);
  assert.equal(en.floor.chooseHiveTitle, 'Which hive should this repo open in?');
  assert.ok(en.floor.hiveFollowConfirm_one, 'singular form');
});
