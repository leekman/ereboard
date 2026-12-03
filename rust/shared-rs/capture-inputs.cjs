'use strict';
// Capture des appels que la suite `test/*.test.cjs` fait aux fonctions exportées de
// `src/shared/`, pour `rust-anything record --inputs test-inputs.jsonl`.
//
// `record --from-tests` ne voit rien : les tests chargent le TS par
// `ts.transpileModule` (test/load-ts.cjs, ou à la main), pas par l'import que
// rust-anything instrumente. Ce préchargement enveloppe donc `transpileModule` :
// pour un fichier de src/shared, il ajoute au JS produit un pied qui remplace
// chaque export bridgé par une enveloppe qui note ses arguments.
//
// Usage (depuis la racine du dépôt) :
//   NODE_OPTIONS="--require $PWD/rust/shared-rs/capture-inputs.cjs" \
//   CAPTURE_OUT=/tmp/raw.jsonl node --test test/*.test.cjs
//   node rust/shared-rs/capture-inputs.cjs --finish /tmp/raw.jsonl > rust/shared-rs/test-inputs.jsonl

const fs = require('node:fs');
const path = require('node:path');

const crate = __dirname;
const root = path.resolve(crate, '..', '..');

const replacer = function (k, v) {
  return v === undefined ? { $undefined: true }
    : typeof v === 'number' ? (Number.isFinite(v) && !Object.is(v, -0) ? v : { $num: Object.is(v, -0) ? '-0' : String(v) })
    : v;
};

function plain(v, seen = new Set()) {
  if (v === null || v === undefined) return true;
  const t = typeof v;
  if (t === 'string') return v.isWellFormed();
  if (t === 'number' || t === 'boolean') return true;
  if (t !== 'object' || seen.has(v)) return false;
  seen.add(v);
  if (Array.isArray(v)) return v.every((x) => plain(x, seen));
  const proto = Object.getPrototypeOf(v);
  if (proto !== Object.prototype && proto !== null) return false;
  return Object.values(v).every((x) => plain(x, seen));
}

if (process.argv[2] === '--finish') {
  // Dédoublonne et plafonne par fonction.
  const cap = Number(process.env.CAPTURE_CAP || 400);
  const seen = new Set();
  const per = new Map();
  for (const line of fs.readFileSync(process.argv[3], 'utf8').split('\n')) {
    if (!line || seen.has(line)) continue;
    seen.add(line);
    const fn = JSON.parse(line).fn;
    const n = per.get(fn) || 0;
    if (n >= cap) continue;
    per.set(fn, n + 1);
    process.stdout.write(`${line}\n`);
  }
  process.stderr.write(`${[...per].map(([f, n]) => `${f}:${n}`).join(' ')}\n`);
} else if (process.env.CAPTURE_OUT) {
  const out = process.env.CAPTURE_OUT;
  const spec = JSON.parse(fs.readFileSync(path.join(crate, 'rust-anything.json'), 'utf8'));
  const byFile = new Map();
  for (const e of spec.exports) {
    const file = path.resolve(root, e.file);
    if (!byFile.has(file)) byFile.set(file, []);
    byFile.get(file).push(e.name);
  }
  // Les tests qui transpilent à la main ne passent pas `fileName` : on reconnaît
  // alors le fichier à son contenu.
  const byText = new Map();
  for (const file of byFile.keys()) byText.set(fs.readFileSync(file, 'utf8'), file);

  global.__captureInputs = function (fn, real) {
    return function (...args) {
      try {
        if (args.every((a) => plain(a))) {
          fs.appendFileSync(out, `${JSON.stringify({ fn, args }, replacer)}\n`);
        }
      } catch { /* argument non sérialisable : ignoré */ }
      return real.apply(this, args);
    };
  };

  // `typescript` n'expose que des getters : on remplace le module en cache par un
  // objet qui en hérite et redéfinit `transpileModule`.
  const tsPath = require.resolve('typescript', { paths: [root] });
  const ts = require(tsPath);
  const transpile = ts.transpileModule;
  const patched = Object.create(ts);
  require.cache[tsPath].exports = patched;
  Object.defineProperty(patched, 'transpileModule', { value: function (source, options) {
    const result = transpile.call(this, source, options);
    const file = options && options.fileName ? path.resolve(options.fileName) : byText.get(source);
    const names = file && byFile.get(file);
    if (names) {
      const wrap = names
        .map((n) => `if (typeof exports[${JSON.stringify(n)}] === 'function') exports[${JSON.stringify(n)}] = global.__captureInputs(${JSON.stringify(n)}, exports[${JSON.stringify(n)}]);`)
        .join('\n');
      result.outputText += `\n;if (global.__captureInputs) {\n${wrap}\n}\n`;
    }
    return result;
  } });
}
