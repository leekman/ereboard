'use strict';

/**
 * god authors a spawn request's `command` as a full command LINE, but the PTY
 * layer takes one executable plus argv, so the line is split with the shared
 * tokenizer. Building the worker launch itself moved to the Rust backend
 * (rust/app); the renderer still splits with this shared module.
 */

const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');

const { tokenizeCommand } = loadTs('src/shared/commandLine.ts');

test('the shared tokenizer keeps quoted values whole', () => {
  assert.deepEqual(tokenizeCommand(`a "b c" 'd e' f`), ['a', 'b c', 'd e', 'f']);
});
