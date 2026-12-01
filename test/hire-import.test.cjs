'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { existsSync, readFileSync } = require('node:fs');
const loadTs = require('./load-ts.cjs');

const { validateHireManifest, isSafeRelPath, HIRE_LIMITS } = loadTs('src/shared/hire.ts');

const manifest = (name) => ({ spec: 'ereboard/hire@1', name });

test('the hire deep link and file import are gone; the review queue stays', () => {
  assert.equal(existsSync('src/main/hire.ts'), false);
  const main = readFileSync('src/main/index.ts', 'utf8');
  for (const gone of ['hire:openFile', 'hire:drainPending', 'setAsDefaultProtocolClient', "'open-url'", 'ereboard://']) {
    assert.ok(!main.includes(gone), gone);
  }
  assert.ok(!readFileSync('electron-builder.yml', 'utf8').includes('protocols:'));
  const preload = readFileSync('src/preload/index.ts', 'utf8');
  for (const gone of ['onHireImport', 'onHireError', 'drainPendingHires', 'importHireFiles']) {
    assert.ok(!preload.includes(gone), gone);
  }
  assert.ok(!readFileSync('src/shared/hire.ts', 'utf8').includes('parseHireDeepLink'));
  assert.match(readFileSync('src/renderer/src/components/ComposeTeamModal.tsx', 'utf8'), /enqueuePendingHires\(result\.manifests\)/);
});

test('closing a hire review clears the remaining batch', () => {
  const app = readFileSync('src/renderer/src/App.tsx', 'utf8');
  assert.match(app, /const closeAddAgentReview = \(\) => \{[\s\S]*?clearPendingHires\(\);[\s\S]*?setAddAgentOpen\(false\);[\s\S]*?\}/);
  assert.match(app, /<AddAgentModal[\s\S]*?onClose=\{closeAddAgentReview\}/);
});

test('review UI exposes progress and an explicit skip without auto-spawn', () => {
  const modal = readFileSync('src/renderer/src/components/AddAgentModal.tsx', 'utf8');
  assert.match(modal, /hireQueueProgress\(hireQueue\)/);
  assert.match(modal, />\{tr\('addAgent\.skipHire'\)\}<\/PixelButton>/);
  assert.match(modal, /finishPendingHire\(\)/);
});

test('workdir: a relative sub-path is accepted and kept', () => {
  const r = validateHireManifest({ ...manifest('Balin'), workdir: 'packages/services/live.global-exam.com' });
  assert.equal(r.ok, true, r.errors.join('; '));
  assert.equal(r.manifest.workdir, 'packages/services/live.global-exam.com');
  assert.equal(HIRE_LIMITS.workdir, 200);
});

test('workdir: normalises a leading ./ and a trailing slash', () => {
  assert.equal(validateHireManifest({ ...manifest('Balin'), workdir: './a' }).manifest.workdir, 'a');
  assert.equal(validateHireManifest({ ...manifest('Balin'), workdir: 'a/b/' }).manifest.workdir, 'a/b');
});

test('workdir: unsafe or malformed values are rejected with a "workdir" error', () => {
  const bad = ['../x', 'a/../../b', '/abs', 'C:\\x', 'a\\b', '', '.', './', 'x'.repeat(201), 42, ['a'], 'a\u0000b'];
  for (const workdir of bad) {
    const r = validateHireManifest({ ...manifest('Balin'), workdir });
    assert.equal(r.ok, false, `should reject ${JSON.stringify(workdir)}`);
    assert.ok(r.errors.some((e) => e.includes('workdir')), `error mentions workdir for ${JSON.stringify(workdir)}: ${r.errors.join('; ')}`);
  }
});

test('isSafeRelPath answers on the raw string after normalisation', () => {
  for (const ok of ['a', 'a/b', './a', 'a/b/', 'a.b/c-d']) assert.equal(isSafeRelPath(ok), true, ok);
  for (const ko of ['', '.', '..', '../x', 'a/../b', '/abs', 'C:\\x', 'a\\b', 'a:b', 'a\u0000b', 'a\nb', 'a\x7fb']) assert.equal(isSafeRelPath(ko), false, ko);
});

test('workdir: null is treated as absent', () => {
  const r = validateHireManifest({ ...manifest('Balin'), workdir: null });
  assert.equal(r.ok, true, r.errors.join('; '));
  assert.equal(r.manifest.workdir, undefined);
});
