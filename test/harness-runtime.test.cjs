'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'md-rt-ud-'));
const electron = require.resolve('electron');
require.cache[electron] = {
  id: electron,
  filename: electron,
  loaded: true,
  exports: {
    app: { getPath: () => userData, getVersion: () => '0.0.0-test', isPackaged: false, getAppPath: () => userData },
    Notification: class { show() {} static isSupported() { return false; } }
  }
};

const { HarnessRuntime } = loadTs('src/main/harnessRuntime.ts');
const { harnessKey } = loadTs('src/main/harnessKey.ts');

const posixOnly = { skip: process.platform === 'win32' ? 'named pipes have no socket file' : false };

// No mempalace / Haiku calls from tests: semantic memory and reflection off.
const CONFIG = { harnessHome: null, notifications: false, semanticMemory: false, reflectEnabled: false };

const homes = [];
function tmpHome() {
  const h = fs.mkdtempSync(path.join(os.tmpdir(), 'mdr-'));
  homes.push(h);
  return h;
}
test.after(() => {
  for (const h of homes) fs.rmSync(h, { recursive: true, force: true });
  fs.rmSync(userData, { recursive: true, force: true });
});

function fakeWc() {
  const sent = [];
  return { sent, isDestroyed: () => false, send: (channel, payload) => sent.push([channel, payload]) };
}

function makeRuntime(home, sinks = []) {
  return new HarnessRuntime(home, { sinks: () => sinks, getConfig: () => CONFIG, otlpUrl: () => null });
}

async function waitFor(pred, ms = 2000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (pred()) return true;
    await new Promise((r) => setTimeout(r, 10));
  }
  return pred();
}

const sockOf = (rt) => path.join(rt.home, 'hive', 'hooks.sock');

test('start() creates the hive registry and binds the hook socket', posixOnly, async (t) => {
  const rt = makeRuntime(tmpHome());
  t.after(() => rt.stop());
  await rt.start();
  assert.ok(fs.existsSync(path.join(rt.home, 'hive', 'registry.json')));
  assert.ok(await waitFor(() => fs.existsSync(sockOf(rt))), 'hooks.sock bound');
});

test('home is normalized and key derives from it', () => {
  const h = tmpHome();
  const rt = makeRuntime(h + '/');
  assert.equal(rt.home, fs.realpathSync(h));
  assert.equal(rt.key, harnessKey(h));
  assert.match(rt.key, /^[0-9a-f]{8}$/);
});

test('a missing home is created before normalization', () => {
  const h = path.join(tmpHome(), 'nested', 'home');
  const rt = makeRuntime(h);
  assert.ok(fs.existsSync(h));
  assert.equal(rt.home, fs.realpathSync(h));
});

test('two runtimes on two homes run together with distinct sockets and keys', posixOnly, async (t) => {
  const a = makeRuntime(tmpHome());
  const b = makeRuntime(tmpHome());
  t.after(async () => { await a.stop(); await b.stop(); });
  await a.start();
  await b.start();
  assert.notEqual(a.key, b.key);
  assert.notEqual(sockOf(a), sockOf(b));
  assert.ok(await waitFor(() => fs.existsSync(sockOf(a)) && fs.existsSync(sockOf(b))));
  assert.notEqual(a.hive, b.hive);
  assert.notEqual(a.ptyToAgent, b.ptyToAgent);
});

test('emit only reaches the runtime’s own sinks', () => {
  const a1 = fakeWc(); const a2 = fakeWc();
  const b1 = fakeWc(); const b2 = fakeWc();
  const a = makeRuntime(tmpHome(), [a1, a2]);
  makeRuntime(tmpHome(), [b1, b2]);
  assert.equal(a.emit('hive:test', { n: 1 }), true);
  assert.deepEqual(a1.sent, [['hive:test', { n: 1 }]]);
  assert.deepEqual(a2.sent, [['hive:test', { n: 1 }]]);
  assert.equal(b1.sent.length + b2.sent.length, 0);
});

test('emit returns false with no sinks and skips destroyed / throwing ones', () => {
  assert.equal(makeRuntime(tmpHome(), []).emit('x', 1), false);
  const dead = { isDestroyed: () => true, send: () => { throw new Error('should not send'); } };
  const boom = { isDestroyed: () => false, send: () => { throw new Error('Object has been destroyed'); } };
  assert.equal(makeRuntime(tmpHome(), [dead, boom]).emit('x', 1), false);
  const ok = fakeWc();
  assert.equal(makeRuntime(tmpHome(), [boom, ok]).emit('x', 1), true);
  assert.equal(ok.sent.length, 1);
});

test('hook events from a hive socket reach only that hive’s sinks', posixOnly, async (t) => {
  const aSink = fakeWc();
  const bSink = fakeWc();
  const a = makeRuntime(tmpHome(), [aSink]);
  const b = makeRuntime(tmpHome(), [bSink]);
  t.after(async () => { await a.stop(); await b.stop(); });
  await a.start();
  await b.start();
  await a.hive.ensureAgent({ id: 'balin-1', name: 'Balin', provider: 'claude', cwd: a.home });
  assert.ok(await waitFor(() => fs.existsSync(sockOf(a))));
  await new Promise((resolve, reject) => {
    const c = net.createConnection(sockOf(a), () => c.write(JSON.stringify({ hook_event_name: 'Notification', agent_id: 'balin-1', message: 'hi' }) + '\n'));
    c.on('data', () => c.end());
    c.on('close', resolve);
    c.on('error', reject);
  });
  assert.ok(await waitFor(() => aSink.sent.some(([ch]) => ch === 'hive:hookEvent')), 'own floor got the hook event');
  assert.equal(bSink.sent.filter(([ch]) => ch === 'hive:hookEvent').length, 0);
});

test('stop() removes the socket, clears timers, runs onStop once, and is idempotent', posixOnly, async () => {
  const rt = makeRuntime(tmpHome());
  await rt.start();
  assert.ok(await waitFor(() => fs.existsSync(sockOf(rt))));
  let ticks = 0;
  rt.addTimer(setInterval(() => { ticks++; }, 5));
  let stops = 0;
  rt.onStop(() => { stops++; });
  rt.onStop(async () => { stops++; });
  await rt.stop();
  const after = ticks;
  await new Promise((r) => setTimeout(r, 50));
  assert.equal(ticks, after, 'interval no longer fires');
  assert.equal(fs.existsSync(sockOf(rt)), false, 'socket removed');
  assert.equal(stops, 2);
  await rt.stop();
  assert.equal(stops, 2, 'second stop is a no-op');
});

test('a failing onStop callback does not prevent the rest of the teardown', posixOnly, async () => {
  const rt = makeRuntime(tmpHome());
  await rt.start();
  let ran = false;
  rt.onStop(() => { throw new Error('boom'); });
  rt.onStop(() => { ran = true; });
  await rt.stop();
  assert.equal(ran, true);
  assert.equal(fs.existsSync(sockOf(rt)), false);
});

test('clearTimer() stops a registered timer and forgets it', async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'hrt-clear-'));
  const rt = makeRuntime(home);
  let ticks = 0;
  const t = setInterval(() => { ticks++; }, 5);
  rt.addTimer(t);
  assert.equal(rt.timerCount(), 1);
  rt.clearTimer(t);
  assert.equal(rt.timerCount(), 0, 'a cleared timer is not kept by the runtime');
  const before = ticks;
  await new Promise((r) => setTimeout(r, 40));
  assert.equal(ticks, before, 'the cleared timer no longer fires');
  await rt.stop();
  fs.rmSync(home, { recursive: true, force: true });
});
