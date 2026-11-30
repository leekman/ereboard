'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const loadTs = require('./load-ts.cjs');

const { HarnessRegistry } = loadTs('src/main/harnessRegistry.ts');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'md-hreg-'));
test.after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const A = path.join(tmp, 'a');
const B = path.join(tmp, 'b');

function makeRegistry(opts = {}) {
  const created = [];
  const reg = new HarnessRegistry((home) => {
    const rt = {
      home,
      starts: 0,
      stops: 0,
      async start() {
        this.starts++;
        if (opts.startDelay) await new Promise((r) => setTimeout(r, opts.startDelay));
        if (opts.failStart && created.length <= opts.failStart) throw new Error('start boom');
      },
      async stop() {
        this.stops++;
        if (opts.failStop) throw new Error('stop boom');
      },
    };
    created.push(rt);
    return rt;
  });
  return { reg, created };
}

test('two floors on the same home share one runtime and one start', async () => {
  const { reg, created } = makeRegistry();
  const r1 = await reg.attach(1, A);
  const r2 = await reg.attach(2, A);
  assert.equal(r1, r2);
  assert.equal(created.length, 1);
  assert.equal(r1.starts, 1);
  assert.deepEqual(reg.floorsOf(A).sort(), [1, 2]);
});

test('two homes give two distinct runtimes', async () => {
  const { reg } = makeRegistry();
  const a = await reg.attach(1, A);
  const b = await reg.attach(2, B);
  assert.notEqual(a, b);
  assert.equal(reg.all().length, 2);
  assert.equal(reg.runtimeFor(1), a);
  assert.equal(reg.byHome(B), b);
});

test('detach stops only when the last floor leaves; other hive untouched', async () => {
  const { reg } = makeRegistry();
  const a = await reg.attach(1, A);
  await reg.attach(2, A);
  const b = await reg.attach(3, B);
  await reg.detach(1);
  assert.equal(a.stops, 0);
  assert.equal(reg.runtimeFor(1), null);
  await reg.detach(2);
  assert.equal(a.stops, 1);
  assert.equal(reg.byHome(A), null);
  assert.equal(b.stops, 0);
  assert.equal(reg.byHome(B), b);
});

test('re-attaching a floor from A to B stops A if alone and starts B', async () => {
  const { reg } = makeRegistry();
  const a = await reg.attach(1, A);
  const b = await reg.attach(1, B);
  assert.equal(a.stops, 1);
  assert.equal(b.starts, 1);
  assert.equal(reg.runtimeFor(1), b);
  assert.deepEqual(reg.floorsOf(A), []);
});

test('concurrent attaches on the same home start once', async () => {
  const { reg, created } = makeRegistry({ startDelay: 5 });
  const [r1, r2] = await Promise.all([reg.attach(1, A), reg.attach(2, A)]);
  assert.equal(r1, r2);
  assert.equal(created.length, 1);
  assert.equal(r1.starts, 1);
});

test('attach on the same home twice is a no-op', async () => {
  const { reg, created } = makeRegistry();
  const r1 = await reg.attach(1, A);
  const r2 = await reg.attach(1, A);
  assert.equal(r1, r2);
  assert.equal(created.length, 1);
});

test('unknown floor: runtimeFor null, detach no-op', async () => {
  const { reg } = makeRegistry();
  assert.equal(reg.runtimeFor(42), null);
  await reg.detach(42);
  assert.equal(reg.byHome(A), null);
  assert.deepEqual(reg.floorsOf(A), []);
});

test('stopAll stops everything', async () => {
  const { reg } = makeRegistry();
  const a = await reg.attach(1, A);
  const b = await reg.attach(2, B);
  await reg.stopAll();
  assert.equal(a.stops, 1);
  assert.equal(b.stops, 1);
  assert.equal(reg.all().length, 0);
  assert.equal(reg.runtimeFor(1), null);
});

test('stopAll clears everything then rethrows the first stop error', async () => {
  const { reg } = makeRegistry({ failStop: true });
  const a = await reg.attach(1, A);
  const b = await reg.attach(2, B);
  await assert.rejects(() => reg.stopAll(), /stop boom/);
  assert.equal(a.stops, 1);
  assert.equal(b.stops, 1);
  assert.equal(reg.all().length, 0);
  assert.equal(reg.runtimeFor(1), null);
});

test('failed start rejects, records nothing, and a later attach retries', async () => {
  const { reg, created } = makeRegistry({ failStart: 1 });
  await assert.rejects(() => reg.attach(1, A), /start boom/);
  assert.equal(reg.runtimeFor(1), null);
  assert.equal(reg.byHome(A), null);
  const r = await reg.attach(1, A);
  assert.equal(created.length, 2);
  assert.equal(reg.runtimeFor(1), r);
});

test('homes are keyed by normalized path (symlink, trailing slash)', async () => {
  const { reg, created } = makeRegistry();
  fs.mkdirSync(A, { recursive: true });
  const link = path.join(tmp, 'link-a');
  fs.symlinkSync(A, link);
  const r1 = await reg.attach(1, A);
  const r2 = await reg.attach(2, link + '/');
  assert.equal(r1, r2);
  assert.equal(created.length, 1);
  assert.equal(reg.byHome(link), r1);
  assert.equal(r1.home, fs.realpathSync.native(A));
});

test('detach racing a pending attach never leaves a stopped runtime live', async () => {
  const { reg } = makeRegistry({ startDelay: 5 });
  await reg.attach(1, A);
  const pending = reg.attach(2, A);
  const d = reg.detach(1);
  await Promise.all([pending, d]);
  const rt = reg.runtimeFor(2);
  assert.ok(rt);
  assert.equal(rt.stops, 0);
  assert.equal(reg.byHome(A), rt);
});

test('detach(last floor) queued before attach(new floor): stop, then fresh runtime', async () => {
  const { reg, created } = makeRegistry({ startDelay: 2 });
  const first = await reg.attach(1, A);
  const d = reg.detach(1);
  const p = reg.attach(2, A);
  await Promise.all([d, p]);
  assert.equal(first.stops, 1);
  const second = reg.runtimeFor(2);
  assert.notEqual(second, first);
  assert.equal(second.starts, 1);
  assert.equal(second.stops, 0);
  assert.equal(created.length, 2);
});

test('detach during a pending first attach records nothing and stops the runtime', async () => {
  const { reg, created } = makeRegistry({ startDelay: 5 });
  const p = reg.attach(1, A);
  const d = reg.detach(1);
  await Promise.all([p, d]);
  assert.equal(created.length, 1);
  assert.equal(created[0].starts, 1);
  assert.equal(created[0].stops, 1);
  assert.equal(reg.runtimeFor(1), null);
  assert.deepEqual(reg.floorsOf(A), []);
  assert.equal(reg.byHome(A), null);
});

test('detach during a pending re-attach to another home leaves the floor nowhere', async () => {
  const { reg, created } = makeRegistry({ startDelay: 5 });
  await reg.attach(1, A);
  const p = reg.attach(1, B);
  const d = reg.detach(1);
  await Promise.all([p, d]);
  assert.equal(reg.runtimeFor(1), null);
  assert.deepEqual(reg.floorsOf(A), []);
  assert.deepEqual(reg.floorsOf(B), []);
  assert.equal(reg.all().length, 0);
  for (const rt of created) assert.equal(rt.stops, 1);
});
