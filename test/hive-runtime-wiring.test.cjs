'use strict';

// Source-level wiring checks for src/main/index.ts: every per-hive service now
// lives on a HarnessRuntime (one per hive home), so index.ts must not keep a
// module-level instance of any of them, nor reach one through a bare name.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');

/** index.ts with comments and plain string literals removed, so prose and
 *  paths like 'memory.md' never count as code. */
function activeSource() {
  return fs.readFileSync('src/main/index.ts', 'utf8')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:\\])\/\/[^\n]*/g, '$1')
    .replace(/'(?:[^'\\\n]|\\.)*'/g, "''")
    .replace(/"(?:[^"\\\n]|\\.)*"/g, '""');
}

const SERVICES = ['HiveManager', 'HookServer', 'MemoryManager', 'MemoryReflector', 'ControlRegistry', 'CircuitBreaker', 'WorkerWakeWatchdog', 'CostLedgerTotals'];
const SINGLETONS = ['hive', 'hookServer', 'memory', 'reflector', 'control', 'breaker', 'workerWake', 'costTotals'];
const MAPS = ['ptyToAgent', 'worktreePaths', 'worktreeOrigins', 'worktreeSubdirs', 'liveWorkers', 'preservedWorktrees'];

test('index.ts constructs no per-hive service (the runtime owns them)', () => {
  const src = activeSource();
  for (const cls of SERVICES) {
    assert.doesNotMatch(src, new RegExp(`new ${cls}\\(`), `${cls} must be built by HarnessRuntime, not index.ts`);
  }
});

test('index.ts never reaches a per-hive singleton through a bare name', () => {
  const src = activeSource();
  // A member access on a bare identifier (not `rt.hive.`, not `x.memory.`, not
  // inside a template-literal path like `${id}/memory.md`).
  const bare = new RegExp(`(?<![\\w.$/\`-])(${SINGLETONS.join('|')})\\.`, 'g');
  const hits = [...src.matchAll(bare)].map((m) => src.slice(Math.max(0, m.index - 30), m.index + 30).replace(/\s+/g, ' '));
  assert.deepEqual(hits, [], 'module-level per-hive singletons are gone; use rt.<service>');
  for (const name of [...SINGLETONS, ...MAPS]) {
    assert.doesNotMatch(src, new RegExp(`^(const|let|var) ${name}\\b`, 'm'), `no module-level ${name}`);
  }
  const bareMap = new RegExp(`(?<![\\w.$])(${MAPS.join('|')})\\b`, 'g');
  const mapHits = [...src.matchAll(bareMap)].map((m) => src.slice(Math.max(0, m.index - 30), m.index + 30).replace(/\s+/g, ' '));
  assert.deepEqual(mapHits, [], 'per-hive bookkeeping maps live on the runtime (rt.<map>)');
});

test('the spawn path never mutates process.env', () => {
  const src = activeSource();
  assert.doesNotMatch(src, /process\.env\[[^\]]+\]\s*=(?!=)/);
});

test('bootstrapHiveServices is gone; runtimes come from a HarnessRegistry', () => {
  const src = activeSource();
  assert.doesNotMatch(src, /function bootstrapHiveServices/);
  assert.match(src, /const harnesses = new HarnessRegistry<HarnessRuntime>\(/);
  assert.match(src, /function runtimeForSender\(wc: Electron\.WebContents\): HarnessRuntime \| null/);
  assert.match(src, /function runtimeForPty\(ptyId: string\): HarnessRuntime \| null/);
  assert.match(src, /function runtimeForHome\(home: string\): HarnessRuntime \| null/);
  assert.match(src, /const ptyHive = new Map<string, string>\(\)/);
  assert.match(src, /async function spawnAgentCore\(opts: AgentSpawnOptions, owner: Electron\.WebContents \| null, rt: HarnessRuntime\)/);
});

test('a stopping runtime tears its own PTYs down (never killAll) and drops them from ptyHive', () => {
  const src = activeSource();
  const at = src.indexOf('function releaseRuntimePtys(');
  assert.ok(at > 0, 'releaseRuntimePtys exists');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /teardownPty\(rt, /);
  assert.match(body, /ptyHive\.delete\(/);
  assert.doesNotMatch(body, /killAll\(/);
  assert.match(src, /rt\.onStop\(\(\) => releaseRuntimePtys\(rt\)\)/);
});

test('per-hive timers are registered on the runtime', () => {
  const src = activeSource();
  for (const fn of ['armRuntimeBeats', 'startWorkerWatcher']) {
    const at = src.indexOf(`function ${fn}(rt: HarnessRuntime)`);
    assert.ok(at > 0, `${fn}(rt) exists`);
    assert.match(src.slice(at, src.indexOf('\n}\n', at)), /rt\.addTimer\(/);
  }
});

test('spawn env carries the hive key in OTEL resource attributes', () => {
  const src = activeSource();
  assert.match(src, /hive\.key=\$\{rt\.key\}/);
});

test('quit and closing time go through every runtime', () => {
  const src = activeSource();
  assert.match(src, /harnesses\.stopAll\(\)/);
  assert.match(src, /for \(const rt of harnesses\.all\(\)\)/);
  assert.match(src, /harnesses\.detach\(/);
});

test('a spawn whose hive stopped meanwhile starts no PTY and rolls back', () => {
  // Raw source: the spawn core holds a `/*` inside a string that the naive
  // comment stripper would swallow.
  const src = fs.readFileSync('src/main/index.ts', 'utf8');
  const at = src.indexOf('async function spawnAgentCore(');
  const body = src.slice(at, src.indexOf('ipcMain.handle(', at));
  const spawns = [...body.matchAll(/ptyManager\.spawn\(/g)].map((m) => m.index);
  assert.equal(spawns.length, 2);
  for (const i of spawns) {
    const guard = body.lastIndexOf('runtimeForHome(rt.home) !== rt', i);
    assert.ok(guard > 0 && body.slice(guard, i).split('\n').length <= 6, 'each ptyManager.spawn is preceded by the stopped-hive check');
  }
  assert.match(body, /rollBackStoppedHiveSpawn\(opts\.id, rt\)/);
  const rb = src.slice(src.indexOf('async function rollBackStoppedHiveSpawn('));
  assert.match(rb.slice(0, rb.indexOf('\n}\n')), /removeWorktree\(/);
});

test('a normal runtime stop keeps agents\' worktrees (workers stay gated)', () => {
  const src = activeSource();
  const at = src.indexOf('function releaseRuntimePtys(');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /teardownPty\(rt, id, \{ keepWorktree: !rt\.liveWorkers\.has\(id\) \}\)/);
});

test('a god-hired worker is carded only on the floor owning its PTY', () => {
  const src = activeSource();
  const at = src.indexOf('async function processSpawnRequest(');
  const body = src.slice(at, src.indexOf('\n}\n', at));
  assert.match(body, /const workerOwner = workerOwnerFloor\(rt, cwd\)/);
  assert.match(body, /spawnAgentCore\(spawnOpts, workerOwner, rt\)/);
  assert.match(body, /workerOwner\.send\(''/);
  assert.doesNotMatch(body, /rt\.emit\(''/, 'hive:agentSpawned is not broadcast to every floor');
});

test('beats re-armed on resume unregister their old timers', () => {
  const src = activeSource();
  const at = src.indexOf('function armRuntimeBeats(rt: HarnessRuntime)');
  assert.match(src.slice(at, src.indexOf('\n}\n', at)), /rt\.clearTimer\(t\)/);
});
