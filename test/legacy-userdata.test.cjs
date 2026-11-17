'use strict';

// One-time carry-over of the pre-rename userData (src/main/legacyUserData.ts).
// The migration runs at import time, so each case stubs `electron` with fresh
// temp paths and re-loads the module.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

function run(setup) {
  const appData = fs.mkdtempSync(path.join(os.tmpdir(), 'gaffer-ud-'));
  const target = path.join(appData, 'Gaffer');
  setup(appData, target);
  const electron = require.resolve('electron');
  require.cache[electron] = {
    id: electron, filename: electron, loaded: true,
    exports: { app: { getPath: (k) => (k === 'appData' ? appData : target) } }
  };
  const origLog = console.log; console.log = () => {};
  try { loadTs('src/main/legacyUserData.ts'); } finally { console.log = origLog; }
  return { appData, target };
}

function write(p, body) { fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, body); }

test('copies the legacy folder into a userData that Chromium already created', () => {
  const { appData, target } = run((appData, target) => {
    const src = path.join(appData, 'munder-difflin');
    write(path.join(src, 'config.json'), '{"onboardingComplete":true}');
    write(path.join(src, 'harness.db'), 'OLD');
    write(path.join(src, 'teams', 'a.json'), 'team');
    write(path.join(src, 'Cache', 'x'), 'cache');
    // What a first launch leaves behind before the migration fix.
    write(path.join(target, 'harness.db'), 'FRESH');
    write(path.join(target, 'harness.db-wal'), 'wal');
    write(path.join(target, 'SingletonLock'), '');
  });
  assert.equal(fs.readFileSync(path.join(target, 'config.json'), 'utf8'), '{"onboardingComplete":true}');
  assert.equal(fs.readFileSync(path.join(target, 'harness.db'), 'utf8'), 'OLD');
  assert.equal(fs.readFileSync(path.join(target, 'teams', 'a.json'), 'utf8'), 'team');
  assert.ok(!fs.existsSync(path.join(target, 'harness.db-wal')), 'stale WAL must go');
  assert.ok(!fs.existsSync(path.join(target, 'Cache')), 'caches are not copied');
  assert.ok(fs.existsSync(path.join(appData, 'munder-difflin', 'config.json')), 'the original stays');
});

test('never touches a Gaffer folder that already has its own config', () => {
  const { target } = run((appData, target) => {
    write(path.join(appData, 'munder-difflin', 'config.json'), 'OLD');
    write(path.join(target, 'config.json'), 'MINE');
  });
  assert.equal(fs.readFileSync(path.join(target, 'config.json'), 'utf8'), 'MINE');
});

test('does nothing without a legacy folder', () => {
  const { target } = run(() => {});
  assert.ok(!fs.existsSync(path.join(target, 'config.json')));
});
