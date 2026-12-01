'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const loadTs = require('./load-ts.cjs');

const { TabModel } = loadTs('src/main/tabModel.ts');

function setup() {
  const m = new TabModel();
  m.addHost(10);
  m.addTab(10, 1);
  m.addTab(10, 2);
  return m;
}

test('addTab appends and activates; activate:false keeps the active tab', () => {
  const m = setup();
  assert.deepEqual(m.tabsOf(10), [1, 2]);
  assert.equal(m.activeOf(10), 2);
  m.addTab(10, 3, { activate: false });
  assert.deepEqual(m.tabsOf(10), [1, 2, 3]);
  assert.equal(m.activeOf(10), 2);
});

test('addTab honours index and implicitly adds an unknown host', () => {
  const m = new TabModel();
  m.addTab(5, 1);
  m.addTab(5, 2, { index: 0 });
  assert.deepEqual(m.tabsOf(5), [2, 1]);
  assert.deepEqual(m.hosts(), [5]);
});

test('addTab of a floor already elsewhere moves it (single host invariant)', () => {
  const m = setup();
  m.addTab(20, 2);
  assert.deepEqual(m.tabsOf(10), [1]);
  assert.equal(m.activeOf(10), 1);
  assert.equal(m.hostOf(2), 20);
});

test('removeTab of active picks right neighbour, else left', () => {
  const m = new TabModel();
  m.addHost(1);
  [1, 2, 3].forEach((f) => m.addTab(1, f));
  m.activate(2);
  assert.deepEqual(m.removeTab(2), { host: 1, empty: false, active: 3 });
  assert.deepEqual(m.removeTab(3), { host: 1, empty: false, active: 1 });
  assert.deepEqual(m.removeTab(1), { host: 1, empty: true, active: null });
  assert.equal(m.hostOf(1), null);
});

test('removeTab of an inactive tab keeps the active one', () => {
  const m = setup();
  assert.deepEqual(m.removeTab(1), { host: 10, empty: false, active: 2 });
});

test('move transfers and activates in the target host', () => {
  const m = setup();
  m.addHost(20);
  assert.deepEqual(m.move(2, 20), { from: 10, fromEmpty: false });
  assert.deepEqual(m.tabsOf(10), [1]);
  assert.ok(m.tabsOf(20).includes(2));
  assert.equal(m.activeOf(20), 2);
  assert.equal(m.hostOf(2), 20);
});

test('move to same host or of unknown floor returns null, no change', () => {
  const m = setup();
  assert.equal(m.move(2, 10), null);
  assert.deepEqual(m.tabsOf(10), [1, 2]);
  assert.equal(m.move(99, 10), null);
  assert.equal(m.removeTab(99), null);
  assert.equal(m.activate(99), null);
});

test('activate returns the host', () => {
  const m = setup();
  assert.equal(m.activate(1), 10);
  assert.equal(m.activeOf(10), 1);
});

test('removeHost returns its floors in order and clears hostOf', () => {
  const m = setup();
  assert.deepEqual(m.removeHost(10), [1, 2]);
  assert.equal(m.hostOf(1), null);
  assert.equal(m.hostOf(2), null);
  assert.deepEqual(m.hosts(), []);
  assert.deepEqual(m.removeHost(10), []);
});

test('hosts keeps insertion order including empty hosts', () => {
  const m = new TabModel();
  m.addHost(3);
  m.addHost(1);
  m.addHost(3);
  assert.deepEqual(m.hosts(), [3, 1]);
  assert.equal(m.activeOf(3), null);
  assert.deepEqual(m.tabsOf(99), []);
});
