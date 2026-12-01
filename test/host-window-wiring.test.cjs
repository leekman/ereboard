'use strict';

// Source-level wiring checks: a floor is a WebContentsView inside a HostWindow
// (a BaseWindow), never its own BrowserWindow. Same style as
// test/hive-runtime-wiring.test.cjs: comments and string literals are stripped
// so prose never counts as code.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');

function stripComments(src) {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:\\])\/\/[^\n]*/g, '$1');
}
const main = () => stripComments(fs.readFileSync('src/main/index.ts', 'utf8'));
const host = () => stripComments(fs.readFileSync('src/main/hostWindow.ts', 'utf8'));

function between(source, startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  assert.ok(start >= 0, `${startMarker} is present`);
  const end = source.indexOf(endMarker, start + startMarker.length);
  return source.slice(start, end > start ? end : undefined);
}

test('index.ts no longer builds or looks up a BrowserWindow per floor', () => {
  const src = main();
  assert.doesNotMatch(src, /new BrowserWindow\(/);
  assert.doesNotMatch(src, /BrowserWindow\.fromWebContents\(/);
  assert.doesNotMatch(src, /\ballWindows\b/);
  assert.doesNotMatch(src, /\bmainWindow\b/);
});

test('index.ts keeps the floor registries keyed by webContents.id', () => {
  const src = main();
  assert.match(src, /const tabs = new TabModel\(\)/);
  assert.match(src, /const hosts = new Map<number, HostWindow>\(\)/);
  assert.match(src, /const floorViews = new Map<number, Electron\.WebContentsView>\(\)/);
  assert.match(src, /function hostWindowOf\(wc: Electron\.WebContents\): Electron\.BaseWindow \| null/);
  assert.match(src, /let activeFloor: Electron\.WebContents \| null/);
  assert.match(src, /let primaryFloor: Electron\.WebContents \| null/);
});

test('createFloor builds a sandboxed, unthrottled WebContentsView with its own partition', () => {
  const body = between(main(), 'function createFloor(', '\n}\n');
  const view = between(body, 'new WebContentsView(', '});');
  assert.match(view, /backgroundThrottling: false/);
  assert.match(view, /sandbox: true/);
  assert.match(view, /contextIsolation: true/);
  assert.match(view, /nodeIntegration: false/);
  assert.match(view, /partition: `persist:floor-\$\{\+\+floorSeq\}`/);
});

test('hostWindow.ts hosts floors as child views of a BaseWindow', () => {
  const src = host();
  assert.match(src, /new BaseWindow\(/);
  assert.match(src, /titleBarStyle: 'hiddenInset'/);
  assert.match(src, /backgroundColor: '#0a0a0a'/);
  assert.match(src, /addChildView\(/);
  assert.match(src, /removeChildView\(/);
  assert.match(src, /TAB_BAR_HEIGHT/);
  assert.match(src, /'tabs:state'/);
  assert.match(src, /tabs\.length >= 2/);
});

function createHostBody(src) {
  return between(src, 'function createHost(', '\n}\n');
}

test('a closing host unloads its floors first, then closes for real (and resumes a quit)', () => {
  const body = createHostBody(main());
  const close = between(body, "win.on('close', (e)", '\n  });');
  assert.match(close, /if \(unloading\) \{ e\.preventDefault\(\); return; \}/);
  const unload = close.indexOf('closeFloorContents(wc, wc.id, ');
  assert.ok(unload >= 0, 'every floor is unloaded before the host closes');
  assert.ok(close.lastIndexOf('e.preventDefault()', unload) >= 0, 'the native close is held meanwhile');
  // The guard is released before the re-close, or the re-close would be held too.
  assert.match(close.slice(unload), /unloading = false;\s*win\.close\(\);\s*if \(appQuitting\) app\.quit\(\);/);
});

test('the host closed handler still cleans up any floor left (BaseWindow does not destroy them)', () => {
  const body = createHostBody(main());
  const closed = between(body, "win.on('closed'", '\n  });');
  assert.match(closed, /hosts\.delete\(host\.id\)/);
  assert.match(closed, /for \(const id of /);
  assert.match(closed, /if \(wc\.isDestroyed\(\)\) onFloorClosed\(wc, id\);/);
  assert.match(closed, /else closeFloorContents\(wc, id\);/);
});

test('a floor webContents closes through beforeunload, cleanup runs from destroyed, with a forced fallback', () => {
  const body = between(main(), 'function closeFloorContents(', '\n}\n');
  assert.match(body, /wc\.close\(\{ waitForBeforeUnload: true \}\)/);
  const destroyed = between(body, "wc.once('destroyed'", '\n  });');
  assert.match(destroyed, /try \{ onFloorClosed\(wc, ownerId\); \} finally \{ done\?\.\(\); \}/);
  assert.match(body, /setTimeout\(\(\) => \{ if \(!wc\.isDestroyed\(\)\) wc\.close\(\); \}, FLOOR_UNLOAD_TIMEOUT_MS\)/);
  assert.match(main(), /const FLOOR_UNLOAD_TIMEOUT_MS = 2000;/);
});

test('focusFloor makes the floor active itself; the tab bar opens no window', () => {
  assert.match(between(main(), 'function focusFloor(', '\n}\n'), /activeFloor = wc;/);
  assert.match(host(), /barContents\.setWindowOpenHandler\(\(\) => \(\{ action: 'deny' \}\)\)/);
});

test('closing is split into confirmFloorClose and onFloorClosed', () => {
  const src = main();
  assert.match(src, /function confirmFloorClose\(wc: Electron\.WebContents\): boolean/);
  assert.match(src, /function onFloorClosed\(wc: Electron\.WebContents, ownerId: number\): void/);
  const confirm = between(src, 'function confirmFloorClose(', '\n}\n');
  assert.match(confirm, /floorCloseWarning\(/);
  assert.match(confirm, /const win = hostWindowOf\(wc\)/);
  assert.match(confirm, /dialog\.showMessageBoxSync\(win, options\)/);
});

test('activate reopens a floor when no host window is left', () => {
  const src = main();
  assert.match(src, /BaseWindow\.getAllWindows\(\)\.length === 0\) createFloor\(\{\}\)/);
});
