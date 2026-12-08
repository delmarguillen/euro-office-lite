// Checks web-apps patch 0011: the spell checking button of the status bar
// says when the text at the cursor is in a language the spell checker has no
// dictionary for, and a tip says so once per language, with "Add dictionary…"
// only where the desktop host offers AddSpellCheckDictionary.
//
// The real Review controller and view of src/web-apps run in a node vm on
// stubs for Backbone and the UI components; underscore is the bundled one.
//
// Run: git submodule update --init --depth 1 src/web-apps
//      node scripts/apply-patches.mjs apply --only web-apps
//      node scripts/test-web-apps-spelling-dictionary.mjs
import { readFileSync } from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { check, finish, projectRoot } from './bridge-test-harness.mjs';

const results = [];
const webApps = path.join(projectRoot, 'src', 'web-apps');
const CONTROLLER = 'apps/common/main/lib/controller/ReviewChanges.js';
const VIEW = 'apps/common/main/lib/view/ReviewChanges.js';

const UKRAINIAN = 1058;
const SPANISH = 3082;
const ENGLISH = 1033;

function languages(withDictionaries) {
  return [
    { code: ENGLISH, displayValue: 'English (United States)', spellcheck: withDictionaries },
    { code: SPANISH, displayValue: 'Español (España)', spellcheck: withDictionaries },
    { code: UKRAINIAN, displayValue: 'Українська (Україна)', spellcheck: false },
  ];
}

// Records the tips the controller opens.
function tipClass(tips) {
  return class SynchronizeTip {
    constructor(options) {
      this.options = options;
      this.handlers = {};
      this.shown = false;
      this.closed = false;
      tips.push(this);
    }
    on(handlers) { Object.assign(this.handlers, handlers); }
    show() { this.shown = true; }
    close() { this.closed = true; }
  };
}

// A button of the status bar as far as the view and the controller use it.
function button(visible = true, disabled = false) {
  return {
    hint: 'Spell checking',
    $el: { is: () => visible },
    pressed: true,
    isDisabled: () => disabled,
    updateHint(text) { this.hint = text; },
    toggle(state) { this.pressed = state; },
  };
}

function load({ desktopFeatures = {} } = {}) {
  const tips = [];
  const calls = [];
  const settings = new Map();
  const context = vm.createContext({});
  context.window = context;
  vm.runInContext(readFileSync(path.join(webApps, 'vendor/underscore/underscore.js'), 'utf8'), context);
  context.define = (deps, factory) => factory();
  context.Backbone = { Controller: { extend: (proto) => proto } };
  context.Common = {
    Controllers: {
      Desktop: {
        isFeatureAvailable: (name) => !!desktopFeatures[name],
        call: (name) => calls.push(name),
      },
    },
    Views: {},
    UI: {
      BaseView: { extend: (proto) => proto },
      Window: { extend: (proto) => proto },
      SynchronizeTip: tipClass(tips),
      FeaturesManager: { canChange: () => true },
      isRTL: () => false,
    },
    localStorage: { setItem: () => {} },
    Utils: {
      InternalSettings: { get: (key) => settings.get(key), set: (key, value) => settings.set(key, value) },
      String: {
        format: (text, ...values) => text.replace(/\{(\d+)\}/g, (_, i) => values[i]),
        htmlEncode: (text) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;'),
      },
    },
  };
  for (const file of [VIEW, CONTROLLER]) {
    vm.runInContext(readFileSync(path.join(webApps, file), 'utf8'), context, { filename: file });
  }
  const viewProto = context.Common.Views.ReviewChanges;
  const view = Object.assign(Object.create(viewProto), { btnsSpelling: [button()], tipSetSpelling: 'Spell checking' });
  const controller = Object.create(context.Common.Controllers.ReviewChanges);
  controller.appPrefix = 'de-';
  controller.view = view;
  controller._state = { textLang: undefined, noDictionaryTips: {} };
  controller.lockToolbar = () => {};
  controller.api = { asc_setSpellCheck: () => {} };
  view.btnsDocLang = [];
  settings.set('de-settings-spellcheck', true);
  return { controller, view, tips, calls, settings, context };
}

const openTips = (tips) => tips.filter((tip) => tip.shown && !tip.closed);

{
  const env = load({ desktopFeatures: { AddSpellCheckDictionary: true } });
  env.controller.setLanguages(languages(true));
  env.controller.onTextLanguage(UKRAINIAN);
  const hint = env.view.btnsSpelling[0].hint;
  check(results, 'text without a dictionary changes the hint of the button',
    hint.includes('Українська (Україна)') && hint !== 'Spell checking', hint);
  check(results, 'text without a dictionary opens one tip naming the language',
    openTips(env.tips).length === 1 && env.tips[0].options.text.includes('Українська (Україна)'),
    env.tips[0] && env.tips[0].options.text);
  check(results, 'the tip offers "Add dictionary…" where the host can add one',
    env.tips[0].options.showLink === true && env.tips[0].options.textLink === env.controller.textAddDictionary);

  env.tips[0].handlers.dontshowclick();
  check(results, '"Add dictionary…" calls the host and closes the tip',
    env.calls.join() === 'AddSpellCheckDictionary' && openTips(env.tips).length === 0, env.calls.join());

  env.controller.onTextLanguage(SPANISH);
  check(results, 'text with a dictionary puts the usual hint back',
    env.view.btnsSpelling[0].hint === 'Spell checking', env.view.btnsSpelling[0].hint);

  env.controller.onTextLanguage(UKRAINIAN);
  check(results, 'the tip shows once per language',
    env.tips.length === 1 && env.view.btnsSpelling[0].hint.includes('Українська'), `${env.tips.length} tips`);

  env.controller.onTurnSpelling('off');
  check(results, 'with spell checking off the usual hint is back',
    env.view.btnsSpelling[0].hint === 'Spell checking', env.view.btnsSpelling[0].hint);

  env.controller.onTurnSpelling('on');
  check(results, 'turning spell checking on in that language shows the tip again',
    env.tips.length === 2 && openTips(env.tips).length === 1, `${env.tips.length} tips`);

  env.controller.onTextLanguage(ENGLISH);
  check(results, 'moving to a language with a dictionary closes the tip', openTips(env.tips).length === 0);
}

{
  const env = load();
  env.controller.setLanguages(languages(true));
  env.controller.onTextLanguage(UKRAINIAN);
  check(results, 'without the host feature the tip has no link',
    env.tips.length === 1 && env.tips[0].options.showLink === false);
}

{
  // Before asc_onSpellCheckInit, and wherever there is no spell checker, no
  // language has a dictionary: that is not news about one language.
  const env = load({ desktopFeatures: { AddSpellCheckDictionary: true } });
  env.controller.setLanguages(languages(false));
  env.controller.onTextLanguage(UKRAINIAN);
  check(results, 'with no dictionary at all nothing is said',
    env.tips.length === 0 && env.view.btnsSpelling[0].hint === 'Spell checking');

  env.controller.setLanguages(languages(true));
  check(results, 'the tip comes when the language list arrives',
    env.tips.length === 1 && openTips(env.tips).length === 1);
}

{
  const env = load();
  env.settings.set('de-settings-spellcheck', false);
  env.controller.setLanguages(languages(true));
  env.controller.onTextLanguage(UKRAINIAN);
  check(results, 'with spell checking off nothing is said',
    env.tips.length === 0 && env.view.btnsSpelling[0].hint === 'Spell checking');
}

{
  const env = load();
  env.view.btnsSpelling = [button(false)];
  env.controller.setLanguages(languages(true));
  env.controller.onTextLanguage(UKRAINIAN);
  check(results, 'with the status bar hidden there is no tip, only the hint',
    env.tips.length === 0 && env.view.btnsSpelling[0].hint.includes('Українська'));

  env.view.btnsSpelling = [button(true)];
  env.controller.onTextLanguage(SPANISH);
  env.controller.onTextLanguage(UKRAINIAN);
  check(results, 'a tip that could not show is shown once the button is there', env.tips.length === 1);
}

{
  const env = load();
  env.controller.setLanguages([{ code: SPANISH, displayValue: 'Español (España)', spellcheck: true }]);
  env.controller.onTextLanguage(1034);
  check(results, 'a language the picker does not list is left alone', env.tips.length === 0);
}

finish(results);
