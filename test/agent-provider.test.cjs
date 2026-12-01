'use strict';
/**
 * Agent-provider registry tests. Self-contained, no test framework — run with
 * `node test/agent-provider.test.cjs` (mirrors test/kg-core.test.cjs). The
 * registry lives in TypeScript (src/shared/agentProvider.ts), so we transpile it
 * and its two dependency-free command-group siblings with the bundled `typescript`
 * compiler into a temp dir and require the result. Checks the shipped
 * provider set and that a removed engine's binary is inferred as custom.
 */

const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const ts = require('typescript');

const SHARED = path.join(__dirname, '..', 'src', 'shared');
const out = fs.mkdtempSync(path.join(os.tmpdir(), 'agentprov-'));
for (const name of ['claudeCommands', 'codexCommands', 'agentProvider']) {
  const src = fs.readFileSync(path.join(SHARED, `${name}.ts`), 'utf8');
  const js = ts.transpileModule(src, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 }
  }).outputText;
  fs.writeFileSync(path.join(out, `${name}.js`), js, 'utf8');
}
const ap = require(path.join(out, 'agentProvider.js'));

let failures = 0;
function test(name, fn) {
  try { fn(); console.log(`  ✓ ${name}`); }
  catch (err) { failures++; console.log(`  ✗ ${name}\n     ${err && err.message}`); }
}

console.log('agent-provider registry tests');

test('only claude, codex, gemini, opencode and custom remain selectable', () => {
  assert.deepStrictEqual(ap.AGENT_PROVIDER_PRESETS.map((p) => p.id), ['claude', 'codex', 'gemini', 'opencode', 'custom']);
  for (const id of ['kimi', 'qwen', 'crush', 'pi', 'copilot', 'cursor', 'antigravity', 'grok']) {
    assert.strictEqual(ap.isAgentProvider(id), false, id);
  }
});

test('a removed engine binary infers as custom', () => {
  for (const bin of ['agy', 'cursor-agent', 'agent', 'kimi', 'qwen', 'crush', 'pi', 'copilot', 'grok']) {
    assert.strictEqual(ap.inferAgentProvider(bin), 'custom', bin);
  }
});

test('codex preset still resolves (no regression)', () => {
  assert.strictEqual(ap.inferAgentProvider('codex'), 'codex');
  assert.strictEqual(ap.providerPreset('codex').defaultCommand, 'codex');
});

if (failures > 0) {
  console.log(`\n${failures} test(s) failed`);
  process.exit(1);
}
console.log('\nAll agent-provider tests passed');
