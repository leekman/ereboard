const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { tabLabel, isOutside } = require('./load-ts.cjs')('src/shared/tabs.ts');
const read = (p) => fs.readFileSync(path.join(__dirname, '..', p), 'utf8');

test('tabLabel uses basename or fallback', () => {
  assert.equal(tabLabel('/a/b/ereboard'), 'ereboard');
  assert.equal(tabLabel(null), 'New floor');
});
test('isOutside', () => {
  const b = { x: 10, y: 10, width: 100, height: 50 };
  assert.equal(isOutside({ x: 50, y: 30 }, b), false);
  assert.equal(isOutside({ x: 110, y: 30 }, b), true);
  assert.equal(isOutside({ x: 50, y: 9 }, b), true);
});
test('wiring', () => {
  const cfg = read('electron.vite.config.ts');
  assert.ok(cfg.includes("tabs: resolve(__dirname, 'src/preload/tabs.ts')"));
  assert.ok(cfg.includes("tabs: resolve(__dirname, 'src/renderer/tabs.html')"));
  const pre = read('src/preload/tabs.ts');
  assert.ok(pre.includes("contextBridge.exposeInMainWorld('tabBar'"));
  for (const c of ['tabs:state', 'tabs:activate', 'tabs:close', 'tabs:new', 'tabs:contextMenu', 'tabs:dragEnd'])
    assert.ok(pre.includes(`'${c}'`), c);
});
