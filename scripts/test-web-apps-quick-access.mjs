// Run after node scripts/apply-patches.mjs apply --only web-apps.
// Exercise the pinned menu, preference dialog and notification handlers.
// Storage survives reconstruction here. Process restarts and geometry need the real app.
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

function read(path) {
  return readFileSync(new URL('../src/web-apps/' + path, import.meta.url), 'utf8').replace(/\r/g, '');
}
const common = 'apps/common/main/lib/';
const source = read(common + 'view/Header.js');
function section(start, end) {
  const i = source.indexOf(start);
  const j = source.indexOf(end, i);
  assert.ok(i >= 0 && j > i, 'Header section missing: ' + start);
  return source.slice(i, j);
}
const setup = section('function onChangeQuickAccess', 'function onAppReady') +
  section('if (me.btnQuickAccess) {', 'if ( !appConfig.twoLevelHeader )');
const dialog = read(common + 'view/CustomizeQuickAccessDialog.js');
const storage = new Map();

class Menu extends EventEmitter {
  constructor({items}) {
    super();
    this.items = items.map(item => ({...item, setChecked(v) { this.checked = v; }}));
  }
  get(key) {
    this.emit('show:before', this);
    const item = this.items.find(x => x.value === key);
    assert.ok(item, 'missing quick access item: ' + key);
    return item;
  }
  toggle(key) {
    const item = this.get(key);
    item.checked = !item.checked;
    this.emit('item:click', this, item);
  }
}
class CheckBox {
  constructor({el, value, labelText}) { Object.assign(this, {el, value, labelText}); }
  show() {}
  getValue() { return this.value ? 'checked' : 'unchecked'; }
}
function button() {
  return {
    visible: true,
    setVisible(v) { this.visible = v; },
    show() { this.visible = true; },
    hide() { this.visible = false; },
  };
}

function start(name, id, compact = false) {
  const main = read('apps/' + name + 'editor/main/app/controller/Main.js');
  const prefix = main.match(/setKeysFilter\('([^,]+)/)[1];
  const bus = new EventEmitter();
  bus.trigger = bus.emit;
  const slot = {visible: true, toggle(v) { this.visible = v; }};
  const me = {
    appPrefix: prefix, btnHome: {hint: 'Home'}, btnSearch: button(), tipSearch: 'Search',
    btnUndo: button(), btnRedo: button(), btnStartOver: id === 'PE' && button(),
    btnQuickAccess: compact ? null : {updateHint() {}, setMenu(menu) { this.menu = menu; }},
  };
  const mode = {isDesktopApp: true, twoLevelHeader: !compact};
  const Common = {
    Views: {}, NotificationCenter: bus,
    UI: {Menu, CheckBox, Window: {extend: x => x, prototype: {initialize() {}, render() {}}}},
    localStorage: {
      getBool: (key, def) => storage.get(key) ?? def,
      setBool: (key, value) => storage.set(key, value),
    },
  };
  const context = vm.createContext({
    appConfig: mode, Common, me, updateDocNamePosition() {},
    window: {[id]: {getController: () => ({getView: () => me})}},
    $: selector => selector === '#slot-btn-dt-home' ? slot : selector,
    define: (_, fn) => fn(),
  });
  vm.runInContext(read('vendor/underscore/underscore-min.js'), context);
  vm.runInContext(setup, context);
  vm.runInContext(dialog, context);
  function settings() {
    const view = Common.Views.CustomizeQuickAccessDialog;
    const d = {
      ...view, options: {...view.options}, close() {},
      getChild: () => ({find: () => ({on() {}})}),
      submit(value) { this.onBtnClick({currentTarget: {attributes: {result: {value}}}}); },
    };
    d.initialize({mode, props: {undo: true, redo: true, startOver: true}});
    d.render();
    return d;
  }
  return {menu: me.btnQuickAccess?.menu, settings, visible: () => [slot.visible, me.btnSearch.visible]};
}

const editors = {document: 'DE', spreadsheet: 'SSE', presentation: 'PE', pdf: 'PDFE'};
for (const [name, id] of Object.entries(editors)) {
  const first = start(name, id);
  assert.deepEqual(first.visible(), [true, true]);
  assert.equal(first.menu.get('home').caption, 'Home');
  assert.equal(first.menu.get('search').caption, 'Search');
  let d = first.settings();
  assert.equal(d.chHome.value, true);
  assert.equal(d.chSearch.value, true);
  d.chHome.value = d.chSearch.value = false;
  d.submit('cancel');
  assert.deepEqual(first.visible(), [true, true]);
  first.menu.toggle('home');
  assert.deepEqual(first.visible(), [false, true]);
  d = first.settings();
  assert.equal(d.chHome.value, false);
  d.chSearch.value = false;
  d.submit('ok');
  assert.deepEqual(first.visible(), [false, false]);
  const next = start(name, id);
  assert.deepEqual(next.visible(), [false, false]);
  assert.equal(next.menu.get('home').checked, false);
  assert.equal(next.menu.get('search').checked, false);
  const compact = start(name, id, true);
  assert.equal(compact.settings().chHome, undefined);
  assert.equal(compact.settings().chSearch, undefined);
  next.menu.toggle('home');
  assert.deepEqual(next.visible(), [true, false]);
  d = next.settings();
  d.chSearch.value = true;
  d.submit('ok');
  assert.deepEqual(start(name, id).visible(), [true, true]);
  console.log('PASS', name);
}
