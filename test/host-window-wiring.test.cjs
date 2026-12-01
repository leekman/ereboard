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
  assert.match(src, /export const BACKGROUND = '#0a0a0a'/);
  assert.match(src, /backgroundColor: BACKGROUND/);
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

// ─── Task 6: several floors as tabs ─────────────────────────────────────────

test('the app menu has New Tab / New Window / Close Tab and no close role', () => {
  const menu = between(main(), 'function installAppMenu(', '\n}\n');
  // Off macOS plain Ctrl+T / Ctrl+W stay with the floors' terminals.
  assert.match(menu, /accelerator: isMac \? 'CmdOrCtrl\+T' : 'Ctrl\+Shift\+T'/);
  assert.match(menu, /accelerator: 'CmdOrCtrl\+Shift\+N'/);
  assert.match(menu, /accelerator: isMac \? 'CmdOrCtrl\+W' : 'Ctrl\+Shift\+W'/);
  assert.doesNotMatch(menu, /role: 'close'/);
  assert.match(menu, /openTab\(\)/);
  assert.match(menu, /openFloor\(\)/);
});

test('Close Tab targets the focused host, never the focused webContents (the bar may hold focus)', () => {
  const src = main();
  const menu = between(src, 'function installAppMenu(', '\n}\n');
  assert.match(menu, /closeActiveTab\(\)/);
  assert.doesNotMatch(menu, /getFocusedWebContents\(/);
  const close = between(src, 'function closeActiveTab(', '\n}\n');
  assert.match(close, /focusedHost\(\)/);
  assert.match(close, /closeTab\(/);
  assert.doesNotMatch(close, /getFocusedWebContents\(/);
  assert.match(between(src, 'function focusedHost(', '\n}\n'), /BaseWindow\.getFocusedWindow\(\)/);
});

test('tabs:* handlers resolve the host from the sending bar and ignore foreign floors', () => {
  const src = main();
  assert.match(between(src, 'function hostOfBar(', '\n}\n'), /\.barContents === sender/);
  for (const ch of ['tabs:activate', 'tabs:close', 'tabs:new']) {
    const h = between(src, `ipcMain.on('${ch}'`, '\n});');
    assert.match(h, /const host = hostOfBar\(evt\.sender\);/, `${ch} resolves its host from evt.sender`);
  }
  for (const ch of ['tabs:activate', 'tabs:close']) {
    const h = between(src, `ipcMain.on('${ch}'`, '\n});');
    assert.match(h, /tabs\.hostOf\(id\) !== host\.id\) return;/, `${ch} ignores a floor of another host`);
  }
  assert.match(between(src, "ipcMain.on('tabs:new'", '\n});'), /openTab\(host\.id\)/);
});

test('closeTab confirms, drops the tab from its host at once, then unloads the floor', () => {
  const src = main();
  assert.match(src, /function closeTab\(floorId: number\): void/);
  const body = between(src, 'function closeTab(', '\n}\n');
  assert.doesNotMatch(body, /harnesses\.attach/);
  // A single tab closes its host through the host's own path (one dialog).
  assert.match(body, /tabs\.tabsOf\(host\.id\)\.length <= 1\) \{ host\.win\.close\(\); return; \}/);
  const confirm = body.indexOf('confirmFloorClose(wc)');
  const remove = body.indexOf('tabs.removeTab(floorId)');
  const detach = body.indexOf('host.detach(view)');
  const unload = body.indexOf('closeFloorContents(wc, floorId)');
  assert.ok(confirm >= 0 && remove > confirm && detach > remove && unload > detach, 'confirm → removeTab → detach → unload');
  // The new active tab is shown and focused.
  assert.match(body, /focusFloor\(/);
  // A floor without a repo leaves openFloors alone (onFloorClosed keeps hadRepo).
  assert.match(between(src, 'function onFloorClosed(', '\n}\n'), /if \(hadRepo && !appQuitting && !allowQuit && !lastWindowQuits\) persistOpenFloors\(\);/);
});

test('a multi-tab host asks once (hostCloseWarning); a single-tab host keeps confirmFloorClose', () => {
  const src = main();
  const close = between(createHostBody(src), "win.on('close', (e)", '\n  });');
  assert.match(close, /here\.length > 1 \? confirmHostClose\(host, here\) : confirmFloorClose\(here\[0\]\)/);
  const confirm = between(src, 'function confirmHostClose(', '\n}\n');
  assert.match(confirm, /hostCloseWarning\(/);
  assert.match(confirm, /harnesses\.runtimeFor\(wc\.id\)/);
  assert.match(confirm, /\.key/);
  assert.match(confirm, /buttons: \['Close window', 'Cancel'\]/);
  assert.match(confirm, /dialog\.showMessageBoxSync\(host\.win, options\)/);
});

test('openTab is gated by multiWindow and opens a floor tab in the focused host', () => {
  const src = main();
  const body = between(src, 'function openTab(', '\n}\n');
  assert.match(body, /if \(!readConfig\(\)\.multiWindow\) return null;/);
  assert.match(body, /createFloor\(\{ floor: true, host: /);
  assert.match(body, /focusFloor\(wc\)/);
  // The tab bar's « + » (window.tabBar.newTab → 'tabs:new') opens a tab in its host.
  assert.match(between(src, "ipcMain.on('tabs:new'", '\n});'), /openTab\(host\.id\)/);
  const preload = stripComments(fs.readFileSync('src/preload/index.ts', 'utf8'));
  assert.doesNotMatch(preload, /window:newTab|window:newFloor/);
});

test('pushTabs builds the bar state from the tab model', () => {
  const body = between(main(), 'function pushTabs(', '\n}\n');
  assert.match(body, /tabLabel\(floors\.repoOf\(id\)\)/);
  assert.match(body, /\.setTabs\(/);
  assert.match(between(main(), 'function refreshHost(', '\n}\n'), /pushTabs\(hostId\)/);
});

test('closeTab hands the primary role over at once and marks the floor as unloading', () => {
  const src = main();
  const body = between(src, 'function closeTab(', '\n}\n');
  const detach = body.indexOf('host.detach(view)');
  const mark = body.indexOf('unloadingFloors.add(floorId)');
  const primary = body.indexOf('if (primaryFloor === wc) {');
  const unload = body.indexOf('closeFloorContents(wc, floorId)');
  assert.ok(detach >= 0 && mark > detach && primary > mark && unload > primary, 'detach → mark → primary → unload');
  assert.match(body, /for \(const w of liveFloors\(\)\) \{ primaryFloor = w; ptyManager\.attachWebContents\(w\); break; \}/);
  // A non-active tab closed from the bar: the active floor gets the focus back.
  assert.match(body, /nextWc\.focus\(\)/);
  assert.match(between(src, 'function liveFloors(', '\n}\n'), /!isFloorLeaving\(id\)/);
  assert.match(between(src, 'function onFloorClosed(', '\n}\n'), /unloadingFloors\.delete\(ownerId\)/);
  // Unloading floors are not "elsewhere" for the host dialog.
  assert.match(between(src, 'function confirmHostClose(', '\n}\n'), /!isFloorLeaving\(id\)/);
});

test('both close dialogs count a hive\'s live terminals through hiveLiveCount', () => {
  const src = main();
  assert.match(src, /function hiveLiveCount\(home: string\): number/);
  assert.match(between(src, 'function confirmFloorClose(', '\n}\n'), /hiveLiveCount\(rt\.home\)/);
  assert.match(between(src, 'function confirmHostClose(', '\n}\n'), /hiveLiveCount\(rt\.home\)/);
});

// ─── Task 7: detach / move a tab ────────────────────────────────────────────

test('moveFloor moves the view between hosts and never reloads the floor', () => {
  const body = between(main(), 'function moveFloor(', '\n}\n');
  assert.match(body, /floorId: number, to: number \| 'new', at\?: \{ x: number; y: number \}/);
  assert.doesNotMatch(body, /loadURL|loadFile|reload/);
  assert.match(body, /\.detach\(view\)/);
  assert.match(body, /\.attach\(view\)/);
  assert.match(body, /tabs\.move\(floorId, /);
  // Refused while either host closes or the floor unloads.
  assert.match(body, /closingHosts\.has\(/);
  assert.match(body, /unloadingFloors\.has\(floorId\)/);
  // The moved floor becomes active + focused in its new host (title, bar, activeFloor).
  assert.match(body, /focusFloor\(wc\)/);
  // The source keeps a visible active tab and its bar, or closes once empty.
  assert.match(body, /fromEmpty/);
  assert.match(body, /from\.win\.close\(\)/);
  assert.match(body, /refreshHost\(from\.id\)/);
  // A new host: at the drop point (clamped), sized like the source; else cascade.
  assert.match(body, /createHost\(/);
  assert.match(body, /clampBounds\(/);
  assert.match(body, /floorCascade\(/);
});

test('tabs:dragEnd detaches only when dropped outside a host with >= 2 tabs', () => {
  const handler = between(main(), "ipcMain.on('tabs:dragEnd'", '\n});');
  assert.match(handler, /hostOfBar\(evt\.sender\)/);
  assert.match(handler, /tabs\.hostOf\(id\) !== host\.id/);
  assert.match(handler, /isOutside\(/);
  assert.match(handler, /host\.win\.getBounds\(\)/);
  assert.match(handler, /tabs\.tabsOf\(host\.id\)\.length < 2/);
  assert.match(handler, /moveFloor\(id, 'new', \{ x: screenX, y: screenY \}\)/);
});

test('tabs:contextMenu offers detach, move to window and close tab', () => {
  const handler = between(main(), "ipcMain.on('tabs:contextMenu'", '\n});');
  assert.match(handler, /hostOfBar\(evt\.sender\)/);
  assert.match(handler, /tabs\.hostOf\(id\) !== host\.id/);
  assert.match(handler, /'Detach to New Window'/);
  assert.match(handler, /moveFloor\(id, 'new'\)/);
  assert.match(handler, /'Move to Window'/);
  assert.match(handler, /moveFloor\(id, h\.id\)/);
  assert.match(handler, /closingHosts\.has\(h\.id\)/);
  assert.match(handler, /h\.win\.getTitle\(\)/);
  assert.match(handler, /'Close Tab'/);
  assert.match(handler, /closeTab\(id\)/);
  assert.match(handler, /Menu\.buildFromTemplate\(/);
  assert.match(handler, /\.popup\(\{ window: host\.win \}\)/);
});

test('ask-me badge: floor reports its count, main stores it per floor and pushes tabs', () => {
  const app = stripComments(fs.readFileSync('src/renderer/src/App.tsx', 'utf8'));
  assert.match(app, /useOpenQuestionCount\(/);
  assert.match(app, /reportAskCount\(/);
  const handler = between(main(), "ipcMain.on('floor:askCount'", '\n});');
  assert.match(handler, /floorViews\.has\(/);
  assert.match(handler, /askCounts\.set\(id/);
  assert.match(handler, /evt\.sender\.id/);
  assert.match(handler, /pushTabs\(/);
  assert.match(between(main(), 'function onFloorClosed', '\n}\n'), /askCounts\.delete\(/);
  assert.match(between(main(), 'function pushTabs', '\n}\n'), /askCounts\.get\(id\)/);
});

// ─── Task 9: restore the tab layout at relaunch ─────────────────────────────

test('persistOpenFloors keeps openFloors in config and saves the layout through persistLayout', () => {
  const body = between(main(), 'function persistOpenFloors(', '\n}\n');
  assert.match(body, /floors\.openRepos\(\)/);
  assert.match(body, /writeConfig\(\{ openFloors: next \}\)/);
  assert.doesNotMatch(body, /floorLayout/);
  assert.match(body, /persistLayout\(\)/);
});

test('persistLayout saves the serialized layout in the kv store, never in config', () => {
  const src = main();
  assert.match(src, /const FLOOR_LAYOUT_KEY = 'floor\.layout'/);
  const body = between(src, 'function persistLayout(', '\n}\n');
  assert.match(body, /serializeLayout\(/);
  assert.match(body, /tabs\.hosts\(\)/);
  // Hosts and floors on their way out are not part of the layout.
  assert.match(body, /closingHosts\.has\(/);
  assert.match(body, /unloadingFloors\.has\(/);
  assert.match(body, /primaryFloor/);
  assert.match(body, /persist\.setKv\(FLOOR_LAYOUT_KEY, layout\)/);
  assert.doesNotMatch(body, /writeConfig|readConfig/);
  // Skipped when unchanged; never while quitting.
  assert.match(body, /JSON\.stringify\(persist\.getKv\(FLOOR_LAYOUT_KEY\)/);
  assert.match(body, /if \(lastLayoutJson === json\) return;/);
  assert.match(body, /appQuitting/);
  assert.match(body, /allowQuit/);
  // No config key for the layout anymore.
  const config = stripComments(fs.readFileSync('src/main/config.ts', 'utf8'));
  assert.doesNotMatch(config, /floorLayout/);
});

test('moving, activating and closing a tab persist the layout', () => {
  const src = main();
  for (const body of [
    between(src, 'function moveFloor(', '\n}\n'),
    between(src, 'function closeTab(', '\n}\n'),
    between(src, "ipcMain.on('tabs:activate'", '\n});')
  ]) {
    assert.match(body, /persistLayout\(\)/);
  }
});

test('a quit never hands the primary role over (window.bounds stays the primary host\'s)', () => {
  const closed = between(main(), 'function onFloorClosed(', '\n}\n');
  const handover = between(closed, 'if (primaryFloor === wc) {', '\n  }\n');
  assert.match(handover, /if \(!appQuitting && !allowQuit\) \{\s*for \(const w of live\) \{ primaryFloor = w; ptyManager\.attachWebContents\(w\); break; \}/);
  // A deliberate close re-saves the layout with the new primary.
  assert.match(handover, /if \(!lastWindowQuits\) persistLayout\(\)/);
});

test('boot restores the tab layout grouped by window through planRestore', () => {
  const src = main();
  const boot = src.slice(src.indexOf('app.whenReady().then('));
  assert.match(boot, /persist\.getKv\(FLOOR_LAYOUT_KEY\)/);
  assert.match(boot, /planRestore\(saved, cfg\.openFloors \?\? \[\], existsSync\)/);
  assert.match(boot, /restoreLayout\(plan\)/);
  assert.match(boot, /createFloor\(\{\}\)/);
  const restore = between(src, 'function restoreLayout(', '\n}\n');
  // The primary floor keeps the default session; every other floor its own partition.
  assert.match(restore, /isPrimary \? \{\} : \{ floor: true \}/);
  // The first floor of a window opens its host; the others join it.
  assert.match(restore, /host: hostId/);
  assert.match(restore, /'new'/);
  assert.match(restore, /savedBounds/);
  // Each host shows its saved active tab; the focus ends on the primary's host.
  assert.match(restore, /tabs\.activate\(/);
  assert.match(restore, /\.show\(/);
  assert.match(restore, /focusFloor\(/);
});

// ─── Final review fix wave ──────────────────────────────────────────────────

test('the View menu acts on the focused host\'s active floor, never through the broken roles', () => {
  const src = main();
  const menu = between(src, 'function installAppMenu(', '\n}\n');
  assert.doesNotMatch(menu, /role: 'viewMenu'/);
  assert.match(menu, /viewMenu\(isMac\)/);
  const view = between(src, 'function viewMenu(', '\n}\n');
  for (const role of ['reload', 'forceReload', 'forcereload', 'toggleDevTools', 'toggledevtools', 'resetZoom', 'zoomIn', 'zoomOut']) {
    assert.doesNotMatch(view, new RegExp(`role: '${role}'`), `no ${role} role`);
  }
  assert.match(view, /accelerator: 'CmdOrCtrl\+R', click: onFloor\(\(wc\) => wc\.reload\(\)\)/);
  assert.match(view, /accelerator: 'CmdOrCtrl\+Shift\+R', click: onFloor\(\(wc\) => wc\.reloadIgnoringCache\(\)\)/);
  assert.match(view, /accelerator: isMac \? 'Alt\+CmdOrCtrl\+I' : 'Ctrl\+Shift\+I', click: onFloor\(\(wc\) => wc\.toggleDevTools\(\)\)/);
  assert.match(view, /'Actual Size'[^\n]*wc\.setZoomLevel\(0\)/);
  assert.match(view, /'Zoom In'[^\n]*wc\.setZoomLevel\(wc\.getZoomLevel\(\) \+ 0\.5\)/);
  assert.match(view, /'Zoom Out'[^\n]*wc\.setZoomLevel\(wc\.getZoomLevel\(\) - 0\.5\)/);
  assert.match(view, /role: 'togglefullscreen'/);
  assert.match(view, /const wc = focusedFloor\(\);/);
  const focused = between(src, 'function focusedFloor(', '\n}\n');
  assert.match(focused, /focusedHost\(\)/);
  assert.match(focused, /tabs\.activeOf\(host\.id\)/);
  assert.match(focused, /floorViews\.get\(id\)/);
  assert.doesNotMatch(focused, /getFocusedWebContents\(/);
});

test('the app menu is installed with multiWindow off too (Close Window, no tab items)', () => {
  const src = main();
  const boot = src.slice(src.indexOf('app.whenReady().then('));
  assert.match(boot, /installAppMenu\(readConfig\(\)\.multiWindow === true\)/);
  assert.doesNotMatch(boot, /if \(readConfig\(\)\.multiWindow\) installAppMenu/);
  const menu = between(src, 'function installAppMenu(', '\n}\n');
  assert.match(menu, /const fileItems: Electron\.MenuItemConstructorOptions\[\] = multiWindow\s*\? \[/);
  const offBranch = between(menu, '\n    : [', '\n    ];');
  assert.match(offBranch, /label: 'Close Window', accelerator: isMac \? 'CmdOrCtrl\+W' : 'Ctrl\+Shift\+W', click: \(\) => \{ focusedHost\(\)\?\.win\.close\(\); \}/);
  assert.doesNotMatch(offBranch, /New Tab|New Window|Close Tab/);
});

test('off macOS the Window menu has no close role (plain Ctrl+W stays with the terminals)', () => {
  const menu = between(main(), 'function installAppMenu(', '\n}\n');
  assert.match(menu, /isMac\s*\? \{ role: 'windowMenu' \}\s*: \{ label: 'Window', submenu: \[\{ role: 'minimize' \}, \{ role: 'zoom' \}\] \}/);
  assert.doesNotMatch(menu, /role: 'close'/);
});

test('floors of a closing host are not live: no role handed to them, not counted alive by the dialogs', () => {
  const src = main();
  const leaving = between(src, 'function isFloorLeaving(', '\n}\n');
  assert.match(leaving, /unloadingFloors\.has\(id\)/);
  assert.match(leaving, /closingHosts\.has\(hostId\)/);
  assert.match(between(src, 'function liveFloors(', '\n}\n'), /!isFloorLeaving\(id\)/);
  assert.match(between(src, 'function confirmFloorClose(', '\n}\n'), /id === ownerId \|\| isFloorLeaving\(id\)/);
  assert.match(between(src, 'function confirmHostClose(', '\n}\n'), /!inHost\.has\(id\) && !isFloorLeaving\(id\)/);
});

test('pty:spawn refuses a sender that is not a live floor (closed tab still unloading)', () => {
  const h = between(main(), "ipcMain.handle('pty:spawn'", '\n});');
  const guard = h.indexOf("if (!floorViews.has(evt.sender.id) || unloadingFloors.has(evt.sender.id)) return { ok: false, error: 'no window' };");
  assert.ok(guard >= 0, 'guard present');
  assert.ok(guard < h.indexOf('hostWindowOf(evt.sender)'), 'before the owner is resolved');
  assert.ok(guard < h.indexOf('spawnAgentCore('), 'before the spawn');
});

test('a floor webContents destroyed outside closeFloorContents is cleaned up once', () => {
  const src = main();
  const create = between(src, 'function createFloor(', '\n}\n');
  const fallback = between(create, "wc.once('destroyed', () => {", '\n  });');
  assert.match(fallback, /if \(closingFloorContents\.has\(ownerId\) \|\| !floorViews\.has\(ownerId\)\) return;/);
  assert.match(fallback, /onFloorClosed\(wc, ownerId\)/);
  assert.match(fallback, /host\.detach\(view\)/);
  assert.match(fallback, /host\.win\.close\(\)/);
  assert.match(fallback, /refreshHost\(host\.id\)/);
  const close = between(src, 'function closeFloorContents(', '\n}\n');
  const add = close.indexOf('closingFloorContents.add(ownerId)');
  assert.ok(add >= 0 && add < close.indexOf("wc.once('destroyed'"), 'marked before its own destroyed handler');
  assert.match(between(close, "wc.once('destroyed'", '\n  });'), /closingFloorContents\.delete\(ownerId\)/);
});

test('the tab bar never navigates away from its page', () => {
  assert.match(host(), /this\.barContents\.on\('will-navigate', \(e\) => e\.preventDefault\(\)\)/);
});

test('releasing or re-binding a floor drops its ask-me badge', () => {
  const src = main();
  for (const [ch, id] of [['floor:release', 'id'], ['floor:chooseRepo', 'senderId']]) {
    const h = between(src, `ipcMain.handle('${ch}'`, '\n});');
    const del = h.indexOf(`askCounts.delete(${id});`);
    assert.ok(del >= 0, `${ch} deletes the count`);
    assert.ok(del < h.indexOf('refreshHost(hostId)'), `${ch} pushes the bar after`);
  }
  const app = stripComments(fs.readFileSync('src/renderer/src/App.tsx', 'utf8'));
  assert.match(app, /window\.cth\.reportAskCount\(askCount\);\s*\}, \[askCount, floorRepo\]\);/);
});

test('middle-click closes the tab it was pressed on, not the one under the release', () => {
  const bar = stripComments(fs.readFileSync('src/renderer/src/tabs/TabBar.tsx', 'utf8'));
  assert.match(bar, /if \(e\.button === 1\) \{ e\.preventDefault\(\); middle\.current = t\.id; return; \}/);
  const up = between(bar, 'const onPointerUp', '\n  };');
  assert.match(up, /const pressed = middle\.current;\s*middle\.current = null;\s*if \(pressed === t\.id\) window\.tabBar\.close\(t\.id\);/);
  assert.doesNotMatch(up, /if \(e\.button === 1\) \{ window\.tabBar\.close\(t\.id\); return; \}/);
});
