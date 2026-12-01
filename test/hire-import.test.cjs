'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { mkdtempSync, readFileSync, writeFileSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
const loadTs = require('./load-ts.cjs');

const { readHireManifestFiles } = loadTs('src/main/hire.ts');
const { validateHireManifest, isSafeRelPath, HIRE_LIMITS } = loadTs('src/shared/hire.ts');

const manifest = (name) => ({ spec: 'ereboard/hire@1', name });

test('batch import keeps every valid manifest and reports invalid files independently', () => {
  const dir = mkdtempSync(join(tmpdir(), 'ereboard-hire-import-'));
  try {
    const balin = join(dir, '01-balin.json');
    const brokenJson = join(dir, '02-broken.json');
    const invalidManifest = join(dir, '03-missing-name.json');
    const dwalin = join(dir, '04-dwalin.json');
    writeFileSync(balin, JSON.stringify(manifest('Balin')));
    writeFileSync(brokenJson, '{ definitely not json');
    writeFileSync(invalidManifest, JSON.stringify({ spec: 'ereboard/hire@1' }));
    writeFileSync(dwalin, JSON.stringify(manifest('Dwalin')));

    const result = readHireManifestFiles([balin, brokenJson, invalidManifest, dwalin]);

    assert.deepEqual(result.manifests.map((m) => m.name), ['Balin', 'Dwalin']);
    assert.equal(result.errors.length, 2);
    assert.match(result.errors[0], /02-broken\.json/);
    assert.match(result.errors[1], /03-missing-name\.json/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('an empty file selection is a valid empty batch', () => {
  assert.deepEqual(readHireManifestFiles([]), { manifests: [], errors: [] });
});

test('batch errors identify the file without exposing its parent directory', () => {
  const path = join(tmpdir(), 'private-project-name', 'missing-hire.json');
  const result = readHireManifestFiles([path]);
  assert.equal(result.manifests.length, 0);
  assert.match(result.errors[0], /missing-hire\.json/);
  assert.doesNotMatch(result.errors[0], /private-project-name/);
});

test('Electron picker and IPC validate the full selection rather than file zero', () => {
  const source = readFileSync('src/main/index.ts', 'utf8');
  const start = source.indexOf("ipcMain.handle('hire:openFile'");
  const end = source.indexOf('\n/**', start);
  const handler = source.slice(start, end);
  assert.ok(start >= 0 && end > start, 'hire import IPC handler is present');
  assert.match(handler, /properties:\s*\['openFile', 'multiSelections'\]/);
  assert.match(handler, /readHireManifestFiles\(res\.filePaths\)/);
  assert.doesNotMatch(handler, /res\.filePaths\[0\]/);
});

test('renderer wiring appends every cold-start and runtime arrival', () => {
  const app = readFileSync('src/renderer/src/App.tsx', 'utf8');
  assert.match(app, /enqueuePendingHires\(\[m\]\)/);
  assert.match(app, /enqueuePendingHires\(queued\)/);
  assert.doesNotMatch(app, /queued\[queued\.length\s*-\s*1\]/);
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
  const start = modal.indexOf('const importHire = async');
  const end = modal.indexOf('const submit = async', start);
  const importFlow = modal.slice(start, end);
  assert.match(importFlow, /enqueuePendingHires\(res\.manifests\)/);
  assert.doesNotMatch(importFlow, /spawnPty/);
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
