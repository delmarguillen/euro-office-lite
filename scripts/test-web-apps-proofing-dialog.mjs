// Exercise the document language dialog and its real ReviewChanges handler.
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = process.argv[2] || fileURLToPath(new URL('../src/web-apps/', import.meta.url));
const read = file => readFileSync(path.join(root, file), 'utf8').replace(/\r\n/g, '\n');
const view = read('apps/common/main/lib/view/LanguageDialog.js');
const controller = read('apps/common/main/lib/controller/ReviewChanges.js');

function dialog(locked) {
  let ui, checked = false, closed = false;
  const calls = [];
  const area = { find() { return area; }, on() {}, text(value) { this.message = value; } };
  function Dialog(options) {
    ui = this;
    this.initialize(options);
    this.show = () => this.render();
    this.getChild = () => area;
    this.onLangSelect = () => {};
    this.close = () => { closed = true; };
    this.getFooterButtons = () => [];
  }
  const Window = {
    extend(methods) { Dialog.prototype = methods; return Dialog; },
    prototype: { initialize() {}, render() {} }
  };
  const Common = {
    Views: {},
    Utils: { InternalSettings: new Map() },
    util: { LanguageInfo: { getLocalLanguageName: () => ['en-US', 'English'] } },
    UI: {
      Window,
      CheckBox: function(options) {
        checked = !!options.checked;
        this.isChecked = () => checked;
        this.getValue = () => checked ? 'checked' : 'unchecked';
        this.on = (event, handler) => { this.change = handler; };
      },
      ComboBoxRecent: function() {
        this.on = this.setValue = this.getSelectedRecord = () => {};
        this.getValue = () => 'es-MX';
      }
    }
  };
  const context = vm.createContext({ Common, define: (_, factory) => factory(), setTimeout() {} });
  context.window = context;
  vm.runInContext(read('vendor/underscore/underscore-min.js'), context);
  vm.runInContext(view, context);
  const start = controller.indexOf('function', controller.indexOf('onDocLanguage: function'));
  const end = controller.indexOf('\n        },', start);
  const open = vm.runInContext('(' + controller.slice(start, end) + '})', context);
  open.call({
    langs: [{ value: 'es-MX', code: 2058 }],
    api: {
      asc_getDefaultLanguage: () => 1033,
      asc_setDefaultLanguage(code, all) { calls.push([code, all]); return locked === 'failed' ? null : !locked; }
    }
  });
  return {
    ui, calls, area, closed: () => closed,
    check() { checked = true; ui.applyAll.change(ui.applyAll, 'checked'); },
    click(result) { ui.onBtnClick({ currentTarget: { attributes: { result: { value: result } } } }); }
  };
}

test('changing the default leaves existing languages alone by default', () => {
  const d = dialog();
  assert.ok(d.ui.getFocusedComponents().includes(d.ui.applyAll));
  d.click('ok');
  assert.deepEqual(d.calls, [[2058, false]]);
});
test('explicit choice, keyboard, cancel and locked text', () => {
  const d = dialog();
  d.check();
  assert.equal(d.area.message, d.ui.textReplaceLanguages);
  d.ui.onPrimary();
  assert.deepEqual(d.calls, [[2058, true]]);
  assert.ok(d.closed());
  const cancelled = dialog();
  cancelled.check();
  cancelled.click('cancel');
  assert.deepEqual(cancelled.calls, []);
  const failed = dialog('failed');
  failed.check();
  failed.click('ok');
  assert.equal(failed.closed(), false);
  assert.equal(failed.area.message, failed.ui.textLanguageFailed);
  const locked = dialog(true);
  locked.check();
  locked.click('ok');
  assert.equal(locked.closed(), false);
  assert.equal(locked.area.message, locked.ui.textLanguageLocked);
});
test('both editors translate the choice, its scope and the lock warning', () => {
  for (const editor of ['documenteditor', 'presentationeditor']) {
    for (const locale of ['de', 'en', 'es', 'fr', 'it', 'ja', 'pt', 'ru', 'uk', 'zh']) {
      const strings = JSON.parse(read('apps/' + editor + '/main/locale/' + locale + '.json'));
      for (const key of ['textApplyAll', 'textReplaceLanguages', 'textLanguageLocked', 'textLanguageFailed']) {
        assert.ok(strings['Common.Views.LanguageDialog.' + key], editor + ' ' + locale + ' ' + key);
      }
    }
  }
});
