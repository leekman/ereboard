'use strict';

// OpenCode paints its own (dark) background regardless of the app theme. The
// spawn hands every agent a COLORFGBG hint and writes a theme into OpenCode's
// per agent config dir. Never into the user's ~/.config.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const { HiveManager } = loadTs('src/main/hive.ts');

function tmpHome() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'md-tui-theme-'));
}

test('opencode: theme lands in the per agent config dir as the system theme', async (t) => {
  const home = tmpHome();
  t.after(() => fs.rmSync(home, { recursive: true, force: true }));
  const hive = new HiveManager(() => home);

  const injection = await hive.ensureAgent(
    { id: 'oc-1', name: 'OpenCode', provider: 'opencode', cwd: home },
    { theme: 'light' }
  );
  const dir = injection.env.OPENCODE_CONFIG_DIR;
  assert.ok(dir, 'OPENCODE_CONFIG_DIR is set');
  assert.ok(dir.startsWith(path.join(home, 'hive', 'agents', 'oc-1')), 'per agent dir, never ~/.config');
  assert.equal(JSON.parse(fs.readFileSync(path.join(dir, 'tui.json'), 'utf8')).theme, 'system');
  assert.equal(JSON.parse(fs.readFileSync(path.join(dir, 'opencode.json'), 'utf8')).theme, 'system');
  assert.equal(injection.env.COLORFGBG, '0;15');
});
