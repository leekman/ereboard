'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');

const { windowsFallbackCandidates } = loadTs('src/main/shellEnv.ts');

const WINDOWS_ENV = {
  APPDATA: 'C:\\Users\\Tester\\AppData\\Roaming',
  LOCALAPPDATA: 'C:\\Users\\Tester\\AppData\\Local',
  USERPROFILE: 'C:\\Users\\Tester'
};

function genericCandidates(command, env = WINDOWS_ENV) {
  const appData = env.APPDATA ?? '';
  const localAppData = env.LOCALAPPDATA ?? '';
  const home = env.USERPROFILE ?? env.HOME ?? '';
  return [
    `${appData}\\npm\\${command}.cmd`,
    `${appData}\\npm\\${command}`,
    `${localAppData}\\Programs\\claude\\${command}.exe`,
    `${home}\\.claude\\local\\${command}.cmd`,
    `${home}\\.claude\\local\\${command}`
  ];
}

test('Codex, OpenCode, Gemini and Claude retain the existing generic fallback order', () => {
  for (const command of ['codex', 'opencode', 'gemini', 'claude']) {
    assert.deepEqual(windowsFallbackCandidates(command, WINDOWS_ENV), genericCandidates(command));
  }
});

test('the removed agy engine gets no special install location', () => {
  assert.deepEqual(windowsFallbackCandidates('agy', WINDOWS_ENV), genericCandidates('agy'));
});
