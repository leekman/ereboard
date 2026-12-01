'use strict';

// PR #205 shipped locales in which the orchestrator is always called
// "Durin". The user can rename it, and this codebase has already fixed that
// exact revert three times in the spawn path. It also replaced several
// per-agent runtime names with the literal "Durin", so the UI named the wrong
// agent — including a confirmation dialog for a destructive restart.
//
// These tests hold both fixes. Ereboard now ships English only.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..');
const read = (p) => fs.readFileSync(path.join(root, p), 'utf8');
const locale = (l) => JSON.parse(read(`src/renderer/src/i18n/locales/${l}.json`));
const LOCALES = ['en'];

function flatten(obj, pre = '', out = {}) {
  for (const [k, v] of Object.entries(obj)) {
    const key = pre ? `${pre}.${k}` : k;
    if (v && typeof v === 'object' && !Array.isArray(v)) flatten(v, key, out);
    else out[key] = v;
  }
  return out;
}
const text = (v) => (Array.isArray(v) ? v.join(' ') : String(v));

test('no locale hardcodes the orchestrator name', () => {
  for (const l of LOCALES) {
    const bad = Object.entries(flatten(locale(l)))
      .filter(([, v]) => /Durin/i.test(text(v)))
      .map(([k]) => k);
    assert.deepEqual(bad, [], `${l}.json hardcodes Durin in: ${bad.join(', ')}`);
  }
});

test('the strings that talk about the orchestrator interpolate {{godName}}', () => {
  const en = flatten(locale('en'));
  // A representative spread: settings, command centre, onboarding, triggers.
  for (const k of ['commandCenter.godDecides',
                   'onboarding.orchestrator.modelNote',
                   'workersTab.liveIntro', 'kanban.newWorkHint']) {
    assert.ok(k in en, `${k} vanished from en.json`);
    assert.match(text(en[k]), /\{\{godName\}\}/, `${k} does not interpolate godName`);
  }
});

test('strings about ONE agent interpolate {{name}}, not the orchestrator', () => {
  // These describe whichever agent is on screen. Naming god here is not a
  // translation nit: "This restarts Durin" on a dialog that restarts Kili is
  // a destructive action describing the wrong target.
  const perAgent = ['commandCenter.runsTheFloor', 'commandCenter.noTerminal',
                    'commandCenter.confirmRestartEngine', 'commandCenter.restartContinueTitle'];
  for (const l of LOCALES) {
    const f = flatten(locale(l));
    for (const k of perAgent) {
      assert.match(text(f[k]), /\{\{name\}\}/, `${l}: ${k} must interpolate {{name}}`);
      assert.doesNotMatch(text(f[k]), /\{\{godName\}\}/, `${l}: ${k} is per-agent, not god`);
    }
  }
});

test('every per-agent string has a call site that actually passes a name', () => {
  const src = read('src/renderer/src/components/CommandCenterPanel.tsx');
  for (const k of ['commandCenter.runsTheFloor', 'commandCenter.noTerminal',
                   'commandCenter.confirmRestartEngine', 'commandCenter.restartContinueTitle']) {
    const call = new RegExp(`t\\('${k.replace('.', '\\.')}',\\s*\\{[^}]*name:`);
    assert.match(src, call, `${k} is used without passing a name`);
  }
});

test('the app runs in English only', () => {
  const src = read('src/renderer/src/i18n/index.ts');
  assert.match(src, /lng: 'en'/);
  assert.match(src, /supportedLngs: \['en'\]/);
  assert.deepEqual(fs.readdirSync(path.join(root, 'src/renderer/src/i18n/locales')), ['en.json']);
});

test('godName reaches i18next as a default variable, so no call site must pass it', () => {
  const src = read('src/renderer/src/i18n/index.ts');
  assert.match(src, /defaultVariables:\s*\{\s*godName:\s*DEFAULT_GOD_NAME\s*\}/);
  assert.match(src, /export function setGodName/);
  // Without an event react-i18next never re-renders, so a rename would not show.
  assert.match(src, /i18n\.emit\('languageChanged'/);
});

test('something actually calls setGodName, or the wiring is dead', () => {
  const hook = read('src/renderer/src/i18n/useGodNameSync.ts');
  assert.match(hook, /setGodName\(/);
  assert.match(hook, /isGod/);
  assert.match(read('src/renderer/src/App.tsx'), /useGodNameSync\(\)/);
});
