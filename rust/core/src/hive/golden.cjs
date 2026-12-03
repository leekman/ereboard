'use strict';
/**
 * Records `golden.json`: the agent-facing text and on-disk files `src/main/hive.ts`
 * produces for fixed inputs. `tests/golden.rs` replays the same inputs against the port.
 *
 *   source rust/tools/agent-env.sh
 *   NODE_PATH=<an Ereboard checkout>/node_modules node rust/core/src/hive/golden.cjs
 *
 * Machine-dependent parts are replaced by placeholders: <BASE> (the temp dir) and
 * <EXEC> (the node binary baked into the launchers). `lastSeen` is zeroed.
 */
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const repo = path.resolve(__dirname, '..', '..', '..', '..');
const loadTs = require(path.join(repo, 'test', 'load-ts.cjs'));
const { HiveManager, repairJsonStrings } = loadTs('src/main/hive.ts');

const base = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'md-golden-')));
const userHome = path.join(base, 'user');
const harness = path.join(base, 'harness');
process.env.HOME = userHome;
process.env.USERPROFILE = userHome;
if (os.homedir() !== userHome) throw new Error('home redirect failed');

const scrub = (v) => {
  const s = JSON.stringify(v).split(base).join('<BASE>').split(JSON.stringify(process.execPath).slice(1, -1)).join('<EXEC>');
  return JSON.parse(s);
};
const read = (...p) => fs.readFileSync(path.join(...p), 'utf8');

const metas = {
  god: { id: 'god-1', name: 'Durin', role: 'orchestrator (god)', capabilities: ['plan', 'review'], cwd: '/w/repo', isGod: true },
  worker: {
    id: 'balin-1', name: 'Balin', role: 'backend dev', cwd: '/w/repo',
    project: { repoRoot: '/r/app', isGit: true, isolated: true, worktreePath: '/w/a1', branch: 'agent/a1', baseBranch: 'main' }
  },
  subdir: {
    id: 'ori-1', name: 'Ori', cwd: '/r/mono/packages/x',
    project: { repoRoot: '/r/mono', isGit: true, isolated: false, subdir: 'packages/x' }
  },
  plain: { id: 'x', name: 'X', cwd: '/w' },
  assistant: { id: 'prep', name: 'Prep', role: 'prep', cwd: '/home/u', isAssistant: true }
};

async function main() {
const out = {};

// identity.md
const bare = new HiveManager(() => null);
out.identity = {};
for (const [k, m] of Object.entries(metas)) out.identity[k] = bare.identityText(m);

// docs written by a fresh bootstrap
const hive = new HiveManager(() => harness);
hive.ensureHive();
const root = path.join(harness, 'hive');
out.docs = {};
for (const f of ['PROTOCOL.md', 'COMMANDS.md', 'board.md', '.gitignore', 'registry.json', 'tasks.json', 'bin/cth-hook.cjs']) {
  out.docs[f] = read(root, f);
}
out.launcherBody = read(root, 'bin', 'hive-node');
out.runtimeBody = read(root, 'bin', 'runtime', 'node');

// injected prompts
await hive.ensureAgent({ id: 'god-1', name: 'Durin', provider: 'claude', cwd: harness, isGod: true });
const dirOf = (id) => path.join(root, 'agents', id);
out.prompt = {};
for (const k of ['god', 'worker', 'subdir', 'plain', 'assistant']) out.prompt[k] = hive.injectedPrompt(metas[k], dirOf(metas[k].id), root);
hive.setOrchestratorMaySpawn(true);
hive.setRuntimeInfo({ version: '0.5.0', packaged: true, appPath: '/Applications/Ereboard.app' });
out.prompt.godSpawnRuntime = hive.injectedPrompt(metas.god, dirOf('god-1'), root);
hive.setRuntimeInfo({ version: '0.5.0-dev', packaged: false });
out.prompt.workerRuntime = hive.injectedPrompt(metas.worker, dirOf('balin-1'), root);
hive.setOrchestratorMaySpawn(false);
hive.setRuntimeInfo(null);

// per-session Claude settings
const shim = path.join(root, 'bin', 'cth-hook.cjs');
const allOn = { 'sequential-thinking': { enabled: true }, time: { enabled: true }, fetch: { enabled: true },
  context7: { enabled: true }, filesystem: { enabled: true }, git: { enabled: true }, 'github-token': { enabled: true },
  db: { enabled: true }, 'email-calendar': { enabled: true }, 'search-with-key': { enabled: true } };
const allOff = Object.fromEntries(Object.keys(allOn).map((k) => [k, { enabled: false }]));
out.hookSettings = {
  bare: hive.hookSettings(shim, '/w/repo', undefined, undefined, []),
  full: hive.hookSettings(shim, '/w/repo', allOn, 'dark', ['/a', '/b']),
  noneEnabled: hive.hookSettings(shim, '/w/repo', allOff, 'light', [])
};

// provider bridges
fs.mkdirSync(path.join(userHome, '.codex'), { recursive: true });
fs.writeFileSync(path.join(userHome, '.codex', 'config.toml'), 'model = "o3"\n');
const gdir = dirOf('gem-1');
const gpath = hive.installGeminiHooks(gdir);
out.gemini = { settings: read(gpath), shim: read(gdir, '.gemini-hive', 'gemini-hook.cjs') };
const cdir = dirOf('cdx-1');
out.codexConfig = read(hive.installCodexHooks(cdir, 'cdx-1'), 'config.toml');
const odir = dirOf('oc-1');
const ohome = hive.installOpenCodePlugin(odir, 'light');
out.opencode = { plugin: read(ohome, 'plugins', 'hive-bridge.js'), tui: read(ohome, 'tui.json'), config: read(ohome, 'opencode.json') };

// spawn injections, one per provider
out.injection = {};
for (const p of ['claude', 'codex', 'gemini', 'opencode', 'custom']) {
  out.injection[p] = await hive.ensureAgent({ id: `inj-${p}`, name: `Inj ${p}`, provider: p, cwd: harness }, { theme: 'dark', extraWritableDirs: ['/x'] });
}

// a worker's files
await hive.ensureAgent({ id: 'w-1', name: 'W', provider: 'claude', cwd: harness });
out.memory = read(dirOf('w-1'), 'memory.md');
out.agentGitignore = read(dirOf('w-1'), '.gitignore');
out.cursor = read(dirOf('w-1'), 'cursor.json');
out.identityFile = read(dirOf('w-1'), 'identity.md');

// the Stop-hook drain
hive.send({ to: 'god-1', act: 'request', subject: 'ping', body: 'hello' }, 'w-1');
out.drain = hive.drainForStop('god-1').reason;

// the malformed-outbox notice
fs.writeFileSync(path.join(dirOf('w-1'), 'outbox', 'broken.json'), '{"to":"god","body":');
hive.routeOnce();
const notice = hive.inbox('w-1').find((m) => m.subject.startsWith('Message NOT delivered'));
out.undeliverable = { subject: notice.subject, body: notice.body };

// the archived-recipient notice and the other bounce subjects
await hive.ensureAgent({ id: 'gone', name: 'Gone', provider: 'claude', cwd: harness });
hive.setArchived('gone', true);
hive.send({ to: 'gone', act: 'query', subject: 'still?', body: '' }, 'w-1');
const archived = hive.inbox('w-1').find((m) => m.subject.includes('is archived'));
out.archivedNotice = { subject: archived.subject, body: archived.body };
await hive.ensureAgent({ id: 'prep', name: 'Prep', provider: 'claude', cwd: harness, isAssistant: true });
await hive.ensureAgent({ id: 'cust', name: 'Cust', provider: 'custom', cwd: harness });
hive.send({ to: 'prep', act: 'request', subject: 'to prep', body: '' }, 'w-1');
hive.send({ to: 'cust', act: 'request', subject: 'to cust', body: '' }, 'w-1');
hive.send({ to: 'nobody', act: 'request', subject: 'to nobody', body: '' }, 'w-1');
out.bounces = hive.inbox('god-1').filter((m) => m.subject.startsWith('[')).map((m) => m.subject).sort();

// the roster line
hive.writeFleetSnapshot({ agents: [
  { id: 'god-1', name: 'Durin', role: 'orchestrator', isGod: true, lastActiveSecAgo: 6, inboxBacklog: 2 },
  { id: 'balin-1', name: 'Balin', role: 'agent', lastActiveSecAgo: 240, inboxBacklog: 0, onHold: true },
  { id: 'dwalin-1', role: 'agent', lastActiveSecAgo: 7200 },
  { id: 'kili', name: 'Kili', lastActiveSecAgo: null }
] });
out.roster = {
  plain: hive.rosterContext(),
  ctx: hive.rosterContext((id) => (id === 'god-1' ? { tokens: 124000, limit: 200000 } : id === 'kili' ? { tokens: 1, limit: 3 } : undefined))
};

// the registry after all of it
const reg = JSON.parse(read(root, 'registry.json'));
for (const a of Object.values(reg.agents)) a.lastSeen = 0;
out.registryAfter = reg;

// repairJsonStrings
out.repair = [
  '{"a":"x\ny"}', '{"a":"x\r\ny"}', '{"a":"C:\\Users\\d"}', '{"a":"\\u00e9 \\u12"}', '{"a":"ok \\" \\\\ \\/ \\b"}',
  '{"a":"é\\q"}\n{"b":1}', '"\\', '{"a":"tab\there"}'
].map((raw) => ({ raw, ...repairJsonStrings(raw) }));

fs.writeFileSync(path.join(__dirname, 'golden.json'), JSON.stringify(scrub(out), null, 2) + '\n');
fs.rmSync(base, { recursive: true, force: true });
console.log('golden.json written');
}
main().catch((e) => { console.error(e); process.exit(1); });
