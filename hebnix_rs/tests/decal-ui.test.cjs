const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../crates/hebnix-app/ui/manage.js'), 'utf8');
const handler = source.slice(source.indexOf('window.showManager = data => {'), source.lastIndexOf('window.ipc.postMessage'));

function manager() {
  const context = {
    state: { page: 'studio-asset', kind: 'decal', busy: false },
    studioAssetView: {}, rankView: {}, creatorView: {}, loadoutView: {},
    document: { activeElement: null }, rows: { contains: () => false },
    window: {}, renders: 0, render() { context.renders++; },
  };
  vm.createContext(context); vm.runInContext(handler, context);
  return context;
}

test('unchanged decal models do not rebuild the picker DOM', () => {
  const c = manager();
  c.window.showManager({ ...c.state, target: 'OCTANE|123' });
  assert.equal(c.renders, 1);
  c.window.showManager({ ...c.state });
  assert.equal(c.renders, 1);
  c.window.showManager({ ...c.state, target: 'OCTANE|456' });
  assert.equal(c.renders, 2);
});

test('target updates keep an open picker intact; patch busy state still renders', () => {
  const c = manager();
  c.document.activeElement = { matches: () => true, closest: () => null };
  c.rows.contains = () => true;
  c.window.showManager({ ...c.state, target: 'OCTANE|123' });
  assert.equal(c.renders, 0);
  assert.equal(c.studioAssetView.pendingRender, true);
  c.window.showManager({ ...c.state, busy: true });
  assert.equal(c.renders, 1);
});

test('decal rerenders restore page, ancestor and active-panel scroll positions', () => {
  const root = { parentElement: null, scrollTop: 920, scrollLeft: 5 };
  let panes = [{ className: 'studio-decal-library', dataset: { decalScroll: 'library' }, scrollTop: 640 },
    { className: 'studio-decal-active', dataset: { decalScroll: 'applied' }, scrollTop: 240 }];
  const rows = { parentElement: root, scrollTop: 30, scrollLeft: 0,
    querySelector: () => null, querySelectorAll: () => panes };
  const context = { state: { page: 'studio-asset', kind: 'decal' }, rows, studioAssetView: {},
    document: { activeElement: null, scrollingElement: root }, window: { patchProgress() {} },
    renderContent() { root.scrollTop = 0; rows.scrollTop = 0; panes = [
      { className: 'changed-library-class', dataset: { decalScroll: 'library' }, scrollTop: 0 },
      { className: 'changed-active-class', dataset: { decalScroll: 'applied' }, scrollTop: 0 }]; },
  };
  vm.createContext(context);
  vm.runInContext(source.slice(source.indexOf('function render() {'), source.indexOf('function renderContent() {')), context);
  context.render();
  assert.equal(root.scrollTop, 920); assert.equal(root.scrollLeft, 5);
  assert.equal(rows.scrollTop, 30); assert.equal(panes[0].scrollTop, 640); assert.equal(panes[1].scrollTop, 240);
  panes[0].scrollTop = 800;
  context.render();
  assert.equal(panes[0].scrollTop, 800); assert.equal(panes[1].scrollTop, 240);
});
