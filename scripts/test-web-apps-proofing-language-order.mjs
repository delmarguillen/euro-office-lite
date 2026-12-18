// Run with Node after applying the web-apps patches. Uses isolated editor methods with in-memory storage and UI stubs.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';

const root = process.argv[2] || fileURLToPath(new URL('../src/web-apps/', import.meta.url));
function source(file) {
  return readFileSync(path.join(root, file + '.js'), 'utf8').replace(/\r\n/g, '\n');
}

function environment() {
  const settings = new Map();
  const storage = new Map([['app-settings-recent-langs', 'es-MX;cs-CZ']]);
  const Common = {
    Controllers: { Desktop: { systemLangs: () => ({ en: true }) } },
    Utils: { InternalSettings: settings },
    localStorage: {
      getItem: key => storage.get(key),
      setItem: (key, value) => storage.set(key, value)
    }
  };
  const context = vm.createContext({ Common });
  context.window = context;
  vm.runInContext(source('vendor/underscore/underscore-min'), context);
  vm.runInContext(source('apps/common/main/lib/util/LanguageInfo'), context);
  return { context, settings, storage, info: Common.util.LanguageInfo };
}

// Read an object method up to its closing brace at the same indentation.
function method(context, file, name) {
  const text = source(file);
  const match = new RegExp('^( +)' + name + ': function *\\(', 'm').exec(text);
  assert.ok(match, file + ' ' + name);
  const start = text.indexOf('function', match.index);
  const end = text.indexOf('\n' + match[1] + '},', start);
  assert.ok(end > start);
  return vm.runInContext('(' + text.slice(start, end) + '})', context);
}

function checkOrder(rows) {
  const names = Array.from(rows, row => row.displayValue);
  const expected = names.slice().sort((a, b) => a.localeCompare(b));
  const index = names.findIndex((name, i) => name !== expected[i]);
  assert.equal(index, -1, 'Expected ' + expected[index] + ' at ' + index + ', got ' + names[index]);
}

function menu() {
  return {
    setRecent(options) { this.recent = options; },
    resetItems(items) { this.items = items; },
    setChecked(index) { this.selected = this.items[index].value; }
  };
}

for (const editor of ['document', 'presentation']) {
  test(editor + ' proofing menus, system language, recent entries and dictionary flags', () => {
    const { context, storage, info } = environment();
    const base = 'apps/' + editor + 'editor/main/app/';
    const holder = { langParaMenu: { menu: menu() }, langTableMenu: { menu: menu() } };
    holder.setLanguages = method(context, base + 'view/DocumentHolder', 'setLanguages');
    const bar = {
      langMenu: menu(), _state: { docProtection: {} }, mode: {},
      btnLanguage: { setDisabled() {} },
      setLanguages: method(context, base + 'view/Statusbar', 'reloadLanguages')
    };
    bar.langMenu.saved = info.getLocalLanguageDisplayName(2058).native;
    const controllers = {
      DocumentHolder: { getView: () => holder },
      Statusbar: bar,
      'Common.Controllers.ReviewChanges': { setLanguages(rows) { this.rows = rows; } }
    };
    const main = {
      getApplication: () => ({ getController: name => controllers[name] }),
      loadLanguages: method(context, base + 'controller/Main', 'loadLanguages'),
      setLanguages: method(context, base + 'controller/Main', 'setLanguages')
    };
    const enabled = ['2058', '1033', '1029'];
    main.loadLanguages(enabled);
    main.setLanguages();
    const rows = controllers['Common.Controllers.ReviewChanges'].rows;
    const offered = Object.entries(info.getLanguages()).filter(([, entry]) => entry[2]);
    assert.deepEqual(Array.from(rows, row => row.code).sort((a, b) => a - b),
      offered.map(([id]) => Number(id)));
    assert.equal(storage.get('app-settings-recent-langs'), 'en-US;es-MX;cs-CZ');
    assert.equal(bar.langMenu.selected, 'es-MX');
    for (const list of [bar.langMenu, holder.langParaMenu.menu, holder.langTableMenu.menu]) {
      assert.equal(list.recent.offset, 1);
      assert.equal(list.recent.count, 5);
      assert.equal(list.items.length, rows.length);
      list.items.forEach((item, i) => {
        const code = item.code ?? item.langid;
        assert.equal(code, rows[i].code);
        assert.equal(item.value, info.getLocalLanguageName(code)[0]);
        assert.equal(item.caption, info.getLocalLanguageDisplayName(code).native);
        assert.equal(item.spellcheck, enabled.includes(String(code)));
      });
    }
    checkOrder(rows);
  });
}

function comboBox(recent) {
  const store = [];
  store.findWhere = ({ value, shortName }) => store.find(model =>
    value !== undefined ? model.get('value') === value : model.get('shortName') === shortName);
  return {
    store,
    setRecent(options) { this.recent = options; },
    setData(rows) {
      this.rows = rows;
      const first = rows.find(row => row.shortName === recent);
      if (first) store.push({ get: key => key === 'isRecent' || first[key] });
      for (const row of rows) store.push({ get: key => row[key] });
    },
    setValue(value) { this.selected = value; },
    getValue() { return this.selected; },
    setDisabled(value) { this.disabled = value; }
  };
}

const sheet = 'apps/spreadsheeteditor/main/app/';
const controller = sheet + 'controller/Spellcheck';
const fileMenu = source(sheet + 'view/FileMenuPanels');
const start = fileMenu.indexOf("var arrLang = SSE.getController('Spellcheck').loadLanguages()");
const end = fileMenu.indexOf('this.chIgnoreUppercase.setValue', start);
assert.ok(start >= 0 && end > start);

for (const panel of ['Spellcheck', 'FileMenuPanels']) {
  function run(codes, selected, recent, blankLanguage) {
    const { context, info, settings } = environment();
    const combo = comboBox(recent);
    const id = name => Number(info.getLocalLanguageCode(name));
    if (blankLanguage) {
      context.AscDesktopEditor = { blankLanguage };
      if (selected) context.Common.localStorage.setItem('sse-spellcheck-locale', String(id(selected)));
    } else {
      settings.set('sse-spellcheck-locale', String(id(selected)));
    }
    const spell = {
      _initSettings: !!blankLanguage,
      mode: { lang: 'en-US' },
      panelSpellcheck: { cmbDictionaryLanguage: combo },
      languages: codes.map(name => String(id(name))),
      loadLanguages: method(context, controller, 'loadLanguages'),
      api: { asc_setDefaultLanguage(value) { this.selected = value; } }
    };
    if (source(controller).includes('findLanguageVariant: function')) {
      spell.findLanguageVariant = method(context, controller, 'findLanguageVariant');
    }
    if (panel === 'Spellcheck') {
      spell.loadLanguages();
      method(context, controller, 'updateLanguages').call(spell);
      if (codes.length) assert.equal(spell.api.selected, combo.selected);
    } else {
      context.SSE = { getController: () => spell };
      const update = vm.runInContext('(function(){' + fileMenu.slice(start, end) + '})', context);
      update.call({ cmbDictionaryLanguage: combo, mode: spell.mode });
    }
    if (!codes.length) {
      assert.equal(combo.disabled, true);
      return;
    }
    assert.deepEqual(Array.from(combo.rows, row => row.shortName).sort(), codes.slice().sort());
    assert.equal(Number(settings.get('sse-spellcheck-locale')), combo.selected);
    return { rows: combo.rows, selected: info.getLocalLanguageName(combo.selected)[0] };
  }

  test(panel + ' native names, accents and regional variants', () => {
    const codes = ['es-MX', 'es-ES', 'es-AR', 'is-IS', 'de-DE', 'cs-CZ', 'sq-AL', 'fr-FR', 'en-US', 'en-AU', 'en-029'];
    const result = run(codes, 'es-MX', 'es-AR');
    assert.equal(result.selected, 'es-MX');
    checkOrder(result.rows);
  });

  test(panel + ' uses the blank language unless a dictionary was chosen', () => {
    const codes = ['en-US', 'es-ES', 'es-MX'];
    assert.equal(run(codes, null, null, 'es-MX').selected, 'es-MX');
    assert.equal(run(codes, 'en-US', null, 'es-MX').selected, 'en-US');
    assert.equal(run(['en-US', 'es-ES'], null, null, 'es-MX').selected, 'es-ES');
    const english = ['en-US', 'en-029'];
    assert.equal(run(english, null, null, 'en-029').selected, 'en-029');
    assert.equal(run(english, 'en-US', null, 'en-029').selected, 'en-US');
    run([], null, null, 'es-MX');
  });

  test(panel + ' preserves fallback priority and empty dictionaries', () => {
    const variants = ['en-AU', 'en-029'];
    assert.equal(run(variants, 'en-US').selected, 'en-029');
    assert.equal(run(variants, 'en-US', 'en-AU').selected, 'en-AU');
    assert.equal(run(variants, 'es-MX').selected, 'en-029');
    assert.equal(run(['de-DE', 'en-US'], 'es-MX').selected,
      panel === 'FileMenuPanels' ? 'en-US' : 'de-DE');
    run([], 'es-MX');
  });
}
