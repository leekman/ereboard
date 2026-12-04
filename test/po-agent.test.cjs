'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');

const loadTs = require('./load-ts.cjs');
const { poAgentId, PO_ROLE, PO_NAME } = loadTs('src/renderer/src/po/poAgent.ts');

test('poAgentId is stable and distinct for two repos with the same name', () => {
  const a = poAgentId('/Users/x/a/web');
  assert.equal(a, poAgentId('/Users/x/a/web'));
  assert.notEqual(a, poAgentId('/Users/x/b/web'));
  assert.match(a, /^po-web-[0-9a-f]{6}$/);
});

test('poAgentId falls back to floor for an unnamed path', () => {
  assert.match(poAgentId('/'), /^po-floor-[0-9a-f]{6}$/);
});

test('poAgentId slugs and truncates the repo name', () => {
  assert.match(poAgentId('/r/My Cool_Repo!!'), /^po-my-cool-repo-[0-9a-f]{6}$/);
  const long = poAgentId('/r/' + 'a'.repeat(40));
  assert.match(long, /^po-a{24}-[0-9a-f]{6}$/);
});

test('PO constants', () => {
  assert.equal(PO_ROLE, 'loremaster (product owner)');
  assert.equal(PO_NAME, 'Loremaster');
});
