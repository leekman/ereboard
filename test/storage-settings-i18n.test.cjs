'use strict';

// The Storage tab's strings exist in every shipped locale, with the
// interpolations the component passes.

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');

const KEYS = [
  'nav.storage',
  'storage.title', 'storage.intro', 'storage.measuring', 'storage.total', 'storage.refresh',
  'storage.purgeSafe', 'storage.nothingToPurge', 'storage.empty',
  'storage.state.safe', 'storage.state.unmerged', 'storage.state.dirty', 'storage.state.active', 'storage.state.orphan', 'storage.state.unknown',
  'storage.delete', 'storage.confirm', 'storage.lossDirty', 'storage.lossUnmerged', 'storage.lossDetached', 'storage.lossUnknown', 'storage.activeHint',
  'storage.refused.active', 'storage.refused.needsConfirmation', 'storage.refused.outsideHarness', 'storage.refused.failed',
  'storage.result'
];

const get = (o, p) => p.split('.').reduce((n, k) => n?.[k], o);

for (const l of ['en', 'ar', 'zh-CN']) {
  test(`${l}: every Storage string exists`, () => {
    const settings = require(path.join(__dirname, '..', 'src/renderer/src/i18n/locales', `${l}.json`)).settings;
    for (const k of KEYS) {
      const v = get(settings, k);
      assert.equal(typeof v, 'string', `settings.${k} missing in ${l}`);
      assert.ok(v.trim().length > 0, `settings.${k} empty in ${l}`);
    }
    assert.match(get(settings, 'storage.purgeSafe'), /\{\{count\}\}/);
    assert.match(get(settings, 'storage.purgeSafe'), /\{\{size\}\}/);
    assert.match(get(settings, 'storage.lossUnmerged'), /\{\{branch\}\}/);
    assert.match(get(settings, 'storage.lossUnmerged'), /\{\{count\}\}/);
    assert.match(get(settings, 'storage.lossDirty'), /\{\{count\}\}/);
    assert.match(get(settings, 'storage.lossDetached'), /\{\{count\}\}/);
  });
}
