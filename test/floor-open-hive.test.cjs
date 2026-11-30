'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const loadTs = require('./load-ts.cjs');

const { decideFloorOpen } = loadTs('src/main/floorOpen.ts');

const own = (repo) => `/munder/${repo.split('/').pop()}`;

// ─── decideFloorOpen (pure) ──────────────────────────────────────────────────

test('a linked repo opens in its hive, without asking, even with hives active', () => {
  const d = decideFloorOpen('/code/app', '/h/app', ['/h/other'], undefined, own);
  assert.deepEqual(d, { kind: 'open', home: '/h/app', link: false });
});

test('a linked repo ignores a choice (its link wins)', () => {
  const d = decideFloorOpen('/code/app', '/h/app', ['/h/other'], { hive: '/h/other' }, own);
  assert.deepEqual(d, { kind: 'open', home: '/h/app', link: false });
});

test("an unlinked repo with choice 'own' opens in its own hive and is linked", () => {
  const d = decideFloorOpen('/code/app', null, ['/h/other'], { hive: 'own' }, own);
  assert.deepEqual(d, { kind: 'open', home: '/munder/app', link: true });
});

test('an unlinked repo joining an active hive opens there and is linked', () => {
  const d = decideFloorOpen('/code/app', null, ['/h/a', '/h/b'], { hive: '/h/b' }, own);
  assert.deepEqual(d, { kind: 'open', home: '/h/b', link: true });
});

test('an unlinked repo with no active hive opens in its own hive (no question)', () => {
  const d = decideFloorOpen('/code/app', null, [], undefined, own);
  assert.deepEqual(d, { kind: 'open', home: '/munder/app', link: true });
});

test('an unlinked repo with an active hive and no choice asks', () => {
  const d = decideFloorOpen('/code/app', null, ['/h/a', '/h/b'], undefined, own);
  assert.deepEqual(d, { kind: 'ask', activeHomes: ['/h/a', '/h/b'] });
});

test('a chosen hive that is not active (anymore) asks again', () => {
  const d = decideFloorOpen('/code/app', null, ['/h/a'], { hive: '/h/gone' }, own);
  assert.deepEqual(d, { kind: 'ask', activeHomes: ['/h/a'] });
});

test('the own-hive probe is not consulted when it is not needed', () => {
  let calls = 0;
  const probe = (r) => { calls++; return own(r); };
  decideFloorOpen('/code/app', '/h/app', ['/h/a'], undefined, probe);
  decideFloorOpen('/code/app', null, ['/h/a'], undefined, probe);
  decideFloorOpen('/code/app', null, ['/h/a'], { hive: '/h/a' }, probe);
  assert.equal(calls, 0);
});

// ─── Wiring (src/main/index.ts, preload) ────────────────────────────────────

const main = () => readFileSync('src/main/index.ts', 'utf8');
const preload = () => readFileSync('src/preload/index.ts', 'utf8');

function between(source, startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  assert.ok(start >= 0, `${startMarker} is present`);
  const end = source.indexOf(endMarker, start + startMarker.length);
  assert.ok(end > start, `${endMarker} follows ${startMarker}`);
  return source.slice(start, end);
}
function handlerBody(source, marker) {
  const start = source.indexOf(marker);
  assert.ok(start >= 0, `${marker} is present`);
  return source.slice(start, source.indexOf('\n});', start));
}

test('floor:chooseRepo opens in the repo hive: no global switch, asks with chooseHive', () => {
  const body = handlerBody(main(), "ipcMain.handle('floor:chooseRepo'");
  assert.doesNotMatch(body, /changeHarnessHome\(/);
  assert.doesNotMatch(body, /switchHarness|confirmSwitch|closes:/);
  assert.match(body, /decideFloorOpen\(/);
  assert.match(body, /chooseHive:/);
  assert.match(body, /attachFloor\(senderId, /, 'this window is attached to the target hive');
  assert.match(body, /setRepoHarness\(repo, /);
  assert.match(body, /harnessHome: /, 'harnessHome follows the last-used hive');
  assert.match(body, /evt\.sender\.reload\(\)/);
});

test('activeHomes are the homes of the running hives', () => {
  assert.match(main(), /function activeHomes\(\): string\[\] \{[\s\S]{0,200}harnesses\.all\(\)/);
});

test('the global home switch is gone: no changeHarnessHome, no closeFloorsNotIn, no attachAllFloors', () => {
  const source = main();
  assert.doesNotMatch(source, /closeFloorsNotIn/);
  assert.doesNotMatch(source, /changeHarnessHome/);
  assert.doesNotMatch(source, /attachAllFloors/);
  assert.doesNotMatch(source, /TODO\(T9\)/);
});

test('floor:openForRepo opens a repo of any hive in a new window', () => {
  const body = handlerBody(main(), "ipcMain.handle('floor:openForRepo'");
  assert.doesNotMatch(body, /this repo works in another harness/);
  assert.match(body, /createWindow\(\{ floor: true, repoRoot: repo \}\)/);
});

test('createWindow attaches only a window bound to a repo, to that repo hive', () => {
  const source = main();
  const body = between(source, 'function createWindow(', "win.on('page-title-updated'");
  assert.doesNotMatch(body, /readConfig\(\)\.harnessHome/);
  assert.match(body, /if \(!bound\.ok\)[\s\S]*attachFloor\(ownerId, /);
  assert.match(body, /repoHive\(opts\.repoRoot\)/);
});

test('the closed handler leaves the hive (harnesses.detach)', () => {
  const source = main();
  const start = source.indexOf("win.on('closed'", source.indexOf('function createWindow('));
  const closed = source.slice(start, source.indexOf('\n  });', start));
  assert.match(closed, /harnesses\.detach\(/);
});

test('boot restores every open floor, whatever its hive', () => {
  const source = main();
  const boot = source.slice(source.indexOf('app.whenReady().then('));
  assert.doesNotMatch(boot, /links\[r\] === home/);
  assert.match(boot, /restored = \(cfg\.openFloors \?\? \[\]\)\.filter\(\(r\) => existsSync\(r\)\)/);
});

test('config:changeHome moves only the sender hive, without relaunching', () => {
  const source = main();
  const handler = handlerBody(source, "ipcMain.handle('config:changeHome'");
  assert.match(handler, /moveHiveHome\(evt\.sender, /);
  const fn = between(source, 'async function moveHiveHome(', '\n}\n');
  assert.doesNotMatch(fn, /app\.relaunch|app\.exit|stopAllRuntimesQuietly|allWindows|getAllWindows/);
  assert.match(fn, /harnesses\.floorsOf\(oldHome\)/);
  assert.match(fn, /harnesses\.detach\(/);
  assert.match(fn, /quietStops\.add\(rt\)/);
  assert.match(fn, /for \(const sub of \['hive', 'palace', 'roster\.json', 'roster-backups', 'rosters'\]\)/);
  // Copy failure: back to the old home, floors reloaded.
  const fail = fn.slice(fn.indexOf('catch (e)'));
  assert.match(fail.slice(0, 600), /reattachAndReload\(floorIds, oldHome\)/);
  // Every repo of the old home is relinked; the floors follow and reload.
  assert.match(fn, /relinkHive\(oldHome, newHome\)/);
  assert.match(fn, /reattachAndReload\(floorIds, newHome\)/);
  assert.match(fn, /await migrateLegacyRosterOfHome\(\)/);
});

test('reattachAndReload blocks writes until each floor reloads', () => {
  const fn = between(main(), 'async function reattachAndReload(', '\n}\n');
  assert.match(fn, /attachFloor\(id, home\)/);
  assert.match(fn, /floorWritesBlocked\.add\(id\)/);
  assert.match(fn, /\.reload\(\)/);
});

test('config:update never takes harnessHome from a floor once a home is configured', () => {
  const body = handlerBody(main(), "ipcMain.handle('config:update'");
  assert.match(body, /if \(hadHome && .*harnessHome/);
  assert.match(body, /attachBoundFloors\(\)/);
});

test('floor:listRepos counts agents of every active hive', () => {
  const body = handlerBody(main(), "ipcMain.handle('floor:listRepos'");
  assert.match(body, /activeHomes\(\)/);
});

test('preload: chooseFloorRepo takes a hive choice and returns chooseHive', () => {
  const src = preload();
  assert.match(src, /opts\?: \{ hive\?: 'own' \| string \}/);
  assert.match(src, /chooseHive: \{ home: string; repos: string\[\] \}\[\]/);
  assert.doesNotMatch(src, /confirmSwitch|switchHarness/);
});

test('FloorRepoPicker asks which hive and drops the old switch confirmation', () => {
  const src = readFileSync('src/renderer/src/components/FloorRepoPicker.tsx', 'utf8');
  assert.match(src, /res\.chooseHive/);
  assert.match(src, /choose\(askHive\.path, 'own'\)/, 'own hive is an explicit choice');
  assert.match(src, /chooseFloorRepo\(path, hive \? \{ hive \} : undefined\)/);
  assert.doesNotMatch(src, /switchConfirm|switchHarness|confirmSwitch/);
  const en = require('../src/renderer/src/i18n/locales/en.json');
  assert.equal(en.floor.switchConfirm, undefined);
  assert.equal(en.floor.chooseHiveTitle, 'Dans quel hive ouvrir ce repo ?');
});
