'use strict';

/**
 * Pins the Electron renderer boundary on every application-created window.
 *
 * The desktop can run inside a hardened container while its web renderer is
 * still unsandboxed: Electron turns `webPreferences.sandbox: false` into an
 * effective renderer `--no-sandbox` switch. Parse the TypeScript AST so comments,
 * unrelated objects, or string markers cannot satisfy this security contract.
 */

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');

// Floors are WebContentsViews created in index.ts; the tab bar's view lives in
// hostWindow.ts. Any BrowserWindow left would be held to the same contract.
const sourcePaths = ['index.ts', 'hostWindow.ts'].map((f) => path.join(__dirname, '..', 'src', 'main', f));
const RENDERER_CTORS = new Set(['BrowserWindow', 'WebContentsView']);

function property(object, name) {
  return object.properties.find((entry) => (
    ts.isPropertyAssignment(entry)
    && ((ts.isIdentifier(entry.name) && entry.name.text === name)
      || (ts.isStringLiteral(entry.name) && entry.name.text === name))
  ));
}

function rendererOptions() {
  const windows = [];
  for (const sourcePath of sourcePaths) {
    const text = fs.readFileSync(sourcePath, 'utf8');
    const source = ts.createSourceFile(sourcePath, text, ts.ScriptTarget.Latest, true);
    const visit = (node) => {
      if (
        ts.isNewExpression(node)
        && ts.isIdentifier(node.expression)
        && RENDERER_CTORS.has(node.expression.text)
      ) {
        windows.push(node.arguments?.[0]);
      }
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
  return windows;
}

test('every renderer (BrowserWindow / WebContentsView) explicitly enables the Chromium renderer sandbox', () => {
  const windows = rendererOptions();
  assert.ok(windows.length >= 2, 'the floor view and the tab bar view are both checked');

  for (const options of windows) {
    assert.ok(options && ts.isObjectLiteralExpression(options), 'renderer options must be literal');
    const webPreferences = property(options, 'webPreferences');
    assert.ok(
      webPreferences && ts.isObjectLiteralExpression(webPreferences.initializer),
      'renderer webPreferences must be literal'
    );
    const sandbox = property(webPreferences.initializer, 'sandbox');
    assert.ok(sandbox, 'renderer must declare sandbox explicitly');
    assert.equal(sandbox.initializer.kind, ts.SyntaxKind.TrueKeyword);
  }
});
