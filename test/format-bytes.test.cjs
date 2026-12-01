'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');

const { formatBytes } = loadTs('src/shared/formatBytes.ts');

test('formatBytes: base 1024, one decimal below 10, none above', () => {
  assert.equal(formatBytes(0), '0 B');
  assert.equal(formatBytes(1536), '1.5 KB');
  assert.equal(formatBytes(3 * 1024 ** 3), '3.0 GB');
  assert.equal(formatBytes(512 * 1024 ** 2), '512 MB');
});
