'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');

const loadTs = require('./load-ts.cjs');
const { unintegrated, missionWorkers, startMission, endMission, agentsToDismiss, missionBlocks, visibleKnownTeams } = loadTs('src/renderer/src/components/missionFlow.ts');

test('unintegrated keeps unmerged, dirty and unknown only', () => {
  const e = (state, name) => ({ path: `/w/${name}`, name, branch: name, state, aheadCount: 1, dirtyCount: 2 });
  const out = unintegrated([e('safe', 'a'), e('unmerged', 'b'), e('dirty', 'c'), e('unknown', 'd')]);
  assert.deepEqual(out.map((x) => x.name), ['b', 'c', 'd']);
  assert.deepEqual(out[0], { name: 'b', branch: 'b', aheadCount: 1, dirtyCount: 2 });
});

const agent = (id, extra = {}) => ({ id, name: id, description: `desc ${id}`, status: 'idle', ...extra });
const SCOPE = ['packages/services/live'];
const NEED = 'Ship the export feature';
const NOW = '2026-12-04T10:00:00.000Z';

function fakeDeps({ agents: list, ...over } = {}) {
  const calls = [];
  let agents = list ?? [
    agent('god', { isGod: true, ptyId: 'pty-god' }),
    agent('lore', { isPo: true, ptyId: 'pty-lore' }),
    agent('w-1', { ephemeral: true, ptyId: 'pty-w-1' }),
    agent('balin', { ptyId: 'pty-balin' }),
    agent('dwalin', { ptyId: 'pty-dwalin' })
  ];
  const deps = {
    agents: () => agents,
    queues: () => ({}),
    slim: (l) => l.map((a) => ({ ...a, slim: true })),
    parkPty: async (id) => { calls.push(`parkPty:${id}`); return { ok: true }; },
    parkAgents: (ids) => {
      calls.push(`parkAgents:${ids.join(',')}`);
      agents = agents.filter((a) => !ids.includes(a.id));
      return { parked: [], queues: {} };
    },
    teamsSave: async (t) => { calls.push('teamsSave'); deps.saved = t; return { ok: true, team: { id: 'T1' } }; },
    teamsForget: async (scope, id) => { calls.push(`teamsForget:${id}`); return true; },
    scopeSet: async () => { calls.push('scopeSet'); return { ok: true }; },
    teamsList: async () => { calls.push('teamsList'); return [{ id: 'T1', agents: [] }, { id: 'K2', agents: [] }]; },
    missionSet: async (s) => { calls.push('missionSet'); deps.mission = s; return { ok: true }; },
    missionClear: async () => { calls.push('missionClear'); return { ok: true }; },
    spawnHire: async (m) => {
      calls.push(`spawnHire:${m.name}`);
      const a = agent(m.name.toLowerCase(), { ptyId: `pty-${m.name.toLowerCase()}` });
      agents = [...agents, a];
      return { agent: a };
    },
    dismiss: async (a) => {
      calls.push(`dismiss:${a.id}`);
      agents = agents.filter((x) => x.id !== a.id);
    },
    resume: async (team) => { calls.push(`resume:${team.id}`); return []; },
    now: () => NOW,
    ...over
  };
  return { deps, calls, setAgents: (l) => { agents = l; } };
}

const manifest = (name) => ({ spec: 'ereboard/hire@1', name });
const START = (over = {}) => ({
  need: NEED, manifests: [manifest('Ori'), manifest('Nori')], scope: SCOPE, summary: '',
  confirmedIds: ['balin', 'dwalin'], ...over
});

test('missionWorkers excludes god, po and ephemeral', () => {
  const out = missionWorkers([
    agent('god', { isGod: true }), agent('lore', { isPo: true }), agent('w-1', { ephemeral: true }),
    agent('balin'), agent('dwalin')
  ]);
  assert.deepEqual(out.map((a) => a.id), ['balin', 'dwalin']);
});

test('start parks the usual team before writing the mission and spawning', async () => {
  const { deps, calls } = fakeDeps();
  const r = await startMission(deps, START());
  assert.equal(r.ok, true);
  assert.deepEqual(calls, [
    'teamsSave', 'parkPty:pty-balin', 'parkPty:pty-dwalin', 'parkAgents:balin,dwalin',
    'missionSet', 'spawnHire:Ori', 'spawnHire:Nori'
  ]);
  assert.deepEqual(deps.mission, { need: NEED, parkedTeamId: 'T1', startedAt: NOW });
  assert.deepEqual(r.mission, deps.mission);
  assert.deepEqual(r.launched.map((a) => a.id), ['ori', 'nori']);
  assert.deepEqual(r.failures, []);
  assert.deepEqual(r.notParked, []);
});

test('start never parks god or po', async () => {
  const { deps, calls } = fakeDeps();
  await startMission(deps, START());
  for (const id of ['pty-god', 'pty-lore', 'pty-w-1']) assert.ok(!calls.includes(`parkPty:${id}`), id);
  assert.deepEqual(deps.saved.agents.map((a) => a.id), ['balin', 'dwalin']);
});

test('start refuses a stale confirmation and does nothing', async () => {
  const { deps, calls } = fakeDeps();
  const r = await startMission(deps, START({ confirmedIds: ['balin'] }));
  assert.equal(r.ok, false);
  assert.equal(r.stale, true);
  assert.ok(!calls.includes('teamsSave'));
  assert.ok(!calls.includes('missionSet'));
  assert.ok(!calls.some((c) => c.startsWith('spawnHire')));
});

test('missionSet failure resumes the parked team and launches nothing', async () => {
  const { deps, calls } = fakeDeps({
    missionSet: async () => { calls.push('missionSet'); return { ok: false, error: 'disk full' }; }
  });
  const r = await startMission(deps, START());
  assert.deepEqual(r, { ok: false, error: 'disk full' });
  assert.ok(calls.includes('resume:T1'));
  assert.ok(calls.indexOf('resume:T1') > calls.indexOf('missionSet'));
  assert.ok(!calls.some((c) => c.startsWith('spawnHire')));
});

test('missionSet failure still returns the error when resuming throws', async () => {
  const { deps, calls } = fakeDeps({
    missionSet: async () => { calls.push('missionSet'); return { ok: false, error: 'disk full' }; },
    resume: async () => { throw new Error('boom'); }
  });
  const r = await startMission(deps, START());
  assert.deepEqual(r, { ok: false, error: 'disk full' });
  assert.ok(!calls.some((c) => c.startsWith('spawnHire')));
});

test('start on an empty floor saves nothing and end resumes nothing', async () => {
  const { deps, calls } = fakeDeps({ agents: [agent('god', { isGod: true, ptyId: 'pty-god' })] });
  const r = await startMission(deps, START({ confirmedIds: [] }));
  assert.equal(r.ok, true);
  assert.ok(!calls.includes('teamsSave'));
  assert.equal(deps.mission.parkedTeamId, undefined);
  const end = await endMission(deps, deps.mission, SCOPE);
  assert.ok(!calls.some((c) => c.startsWith('resume')));
  assert.ok(calls.includes('missionClear'));
  assert.deepEqual(end.notes, []);
});

test('spawn failures are reported per agent and the mission stays active', async () => {
  const { deps, calls } = fakeDeps();
  const base = deps.spawnHire;
  deps.spawnHire = async (m) => (m.name === 'Nori' ? { error: 'no provider' } : base(m));
  const r = await startMission(deps, START());
  assert.equal(r.ok, true);
  assert.deepEqual(r.launched.map((a) => a.id), ['ori']);
  assert.deepEqual(r.failures, ['Nori: no provider']);
  assert.ok(!calls.includes('missionClear'));
  assert.equal(deps.mission.need, NEED);
});

test('end dismisses exactly the mission workers then clears then resumes', async () => {
  const { deps, calls, setAgents } = fakeDeps();
  setAgents([
    agent('god', { isGod: true }), agent('lore', { isPo: true }), agent('w-1', { ephemeral: true }),
    agent('ori'), agent('nori')
  ]);
  const r = await endMission(deps, { need: NEED, parkedTeamId: 'T1', startedAt: NOW }, SCOPE);
  assert.deepEqual(calls, ['dismiss:ori', 'dismiss:nori', 'missionClear', 'teamsList', 'resume:T1']);
  assert.equal(r.cleared, true);
  assert.deepEqual(r.notes, []);
  assert.deepEqual(deps.agents().map((a) => a.id), ['god', 'lore', 'w-1']);
});

test('end stops before recalling when missionClear fails', async () => {
  for (const clear of [async () => ({ ok: false, error: 'disk' }), async () => { throw new Error('boom'); }]) {
    const { deps, calls, setAgents } = fakeDeps({ missionClear: clear });
    setAgents([agent('ori')]);
    const r = await endMission(deps, { need: NEED, parkedTeamId: 'T1', startedAt: NOW }, SCOPE);
    assert.equal(r.cleared, false);
    assert.ok(!calls.some((c) => c.startsWith('resume')));
    assert.equal(r.notes.length, 1);
    assert.match(r.notes[0], /could not be closed/);
  }
});

test('agentsToDismiss excludes god, po, ephemeral and keptIds', () => {
  const list = [agent('god', { isGod: true }), agent('lore', { isPo: true }), agent('w-1', { ephemeral: true }), agent('dwalin'), agent('ori')];
  assert.deepEqual(agentsToDismiss(list, { need: NEED, startedAt: NOW, keptIds: ['dwalin'] }).map((a) => a.id), ['ori']);
  assert.deepEqual(agentsToDismiss(list, { need: NEED, startedAt: NOW }).map((a) => a.id), ['dwalin', 'ori']);
});

test('end keeps going when one dismiss fails', async () => {
  const { deps, calls, setAgents } = fakeDeps();
  setAgents([agent('ori'), agent('nori')]);
  const base = deps.dismiss;
  deps.dismiss = async (a) => { if (a.id === 'ori') { calls.push('dismiss:ori'); throw new Error('pty stuck'); } return base(a); };
  const r = await endMission(deps, { need: NEED, parkedTeamId: 'T1', startedAt: NOW }, SCOPE);
  assert.ok(calls.includes('dismiss:nori'));
  assert.ok(calls.includes('resume:T1'));
  assert.ok(calls.includes('missionClear'));
  assert.deepEqual(r.notes, ['ori: pty stuck']);
});

test('end with a missing parked team clears the mission with a note', async () => {
  const { deps, calls, setAgents } = fakeDeps();
  setAgents([agent('ori')]);
  const r = await endMission(deps, { need: NEED, parkedTeamId: 'GONE', startedAt: NOW }, SCOPE);
  assert.ok(!calls.some((c) => c.startsWith('resume')));
  assert.ok(calls.includes('missionClear'));
  assert.deepEqual(r.notes, ['The usual company could not be found; it was not recalled.']);
});

test('start records agents whose PTY resisted as keptIds', async () => {
  const { deps } = fakeDeps();
  deps.parkPty = async (id) => (id === 'pty-dwalin' ? { ok: false, error: 'busy' } : { ok: true });
  const r = await startMission(deps, START());
  assert.equal(r.ok, true);
  assert.deepEqual(r.notParked, ['dwalin']);
  assert.deepEqual(deps.mission, { need: NEED, parkedTeamId: 'T1', startedAt: NOW, keptIds: ['dwalin'] });
});

test('end never dismisses keptIds agents', async () => {
  const { deps, calls, setAgents } = fakeDeps();
  setAgents([agent('god', { isGod: true }), agent('dwalin'), agent('ori')]);
  await endMission(deps, { need: NEED, parkedTeamId: 'T1', startedAt: NOW, keptIds: ['dwalin'] }, SCOPE);
  assert.deepEqual(calls.filter((c) => c.startsWith('dismiss')), ['dismiss:ori']);
  assert.deepEqual(deps.agents().map((a) => a.id), ['god', 'dwalin']);
});

test('missionBlocks is null without a mission and a message with one', () => {
  assert.equal(missionBlocks(null), null);
  assert.equal(missionBlocks({ need: NEED, startedAt: NOW }), 'A quest is under way — finish it first.');
});

test('visibleKnownTeams hides the parked team only', () => {
  const teams = [{ id: 't1' }, { id: 't2' }];
  assert.deepEqual(visibleKnownTeams(teams, null), teams);
  assert.deepEqual(visibleKnownTeams(teams, { need: NEED, startedAt: NOW }), teams);
  assert.deepEqual(visibleKnownTeams(teams, { need: NEED, startedAt: NOW, parkedTeamId: 't1' }), [{ id: 't2' }]);
});

test('loadMission restores the banner state and guards resume', () => {
  assert.notEqual(missionBlocks({ need: NEED, startedAt: NOW, parkedTeamId: 't1' }), null);
});
