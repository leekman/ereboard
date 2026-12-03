'use strict';

// Source-level checks of the renderer side of tabs and floors. The window and
// tab plumbing moved from Electron's main process to the Rust backend
// (rust/app). Comments are stripped so prose never counts as code.

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');

function stripComments(src) {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:\\])\/\/[^\n]*/g, '$1');
}
const app = () => stripComments(fs.readFileSync('src/renderer/src/App.tsx', 'utf8'));

function between(source, startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  assert.ok(start >= 0, `${startMarker} is present`);
  const end = source.indexOf(endMarker, start + startMarker.length);
  return source.slice(start, end > start ? end : undefined);
}

test('ask-me badge: the floor reports its open-question count', () => {
  const src = app();
  assert.match(src, /useOpenQuestionCount\(/);
  assert.match(src, /reportAskCount\(/);
});

test('releasing or re-binding a floor re-reports its ask-me badge', () => {
  assert.match(app(), /window\.cth\.reportAskCount\(askCount\);\s*\}, \[askCount, floorRepo\]\);/);
});

test('middle-click closes the tab it was pressed on, not the one under the release', () => {
  const bar = stripComments(fs.readFileSync('src/renderer/src/tabs/TabBar.tsx', 'utf8'));
  assert.match(bar, /if \(e\.button === 1\) \{ e\.preventDefault\(\); middle\.current = t\.id; return; \}/);
  const up = between(bar, 'const onPointerUp', '\n  };');
  assert.match(up, /const pressed = middle\.current;\s*middle\.current = null;\s*if \(pressed === t\.id\) window\.tabBar\.close\(t\.id\);/);
  assert.doesNotMatch(up, /if \(e\.button === 1\) \{ window\.tabBar\.close\(t\.id\); return; \}/);
});
