// Checks web-apps patches 0017/0018, 0023/0024 and sdkjs patch 0023. One checkbox displays paragraph
// and absolute line spacing in points, independently of ruler units.
// The editor model of src/sdkjs runs in a node vm (sdkjs-word-test-harness).
// On top of it the script loads these web-apps files as they are:
// Common.Utils.Metric (utils.js), the spinner (BaseView.js, MetricSpinner.js),
// the paragraph panel (ParagraphSettings.js), the paragraph dialog
// (ParagraphSettingsAdvanced.js), the Layout tab (Toolbar.js, PageLayout.js),
// the settings panel (FileMenuPanels.js) and the start-up and "units changed"
// code of Main.js. jQuery and the other widgets are stand-ins without a DOM.
// A value is typed into a spinner as the keyboard does (setValue), the view
// hands millimeters to the api, and the api methods of word/api.js change the
// document.
//
// "Twips" below are read from the Editor.bin BinaryFileWriter writes, the file
// the app hands to x2t. Multiple line spacing is read as a factor.
// This script does not run x2t or inspect a DOCX.
//
// The default settings also run on the web-apps files of the submodule commit
// (git show HEAD:<file>, without patches). With the new setting left alone,
// the fields and the twips must be the same as there.
//
// Run: node scripts/apply-patches.mjs apply
//      node scripts/test-web-apps-paragraph-spacing-unit.mjs [path/to/sdkjs [path/to/web-apps [path/to/previous-sdkjs]]]
//      node scripts/apply-patches.mjs revert
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { openWordEditor } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || fileURLToPath(new URL('../src/sdkjs/', import.meta.url));
const webAppsRoot = process.argv[3] || fileURLToPath(new URL('../src/web-apps/', import.meta.url));

const LIBRARIES = ['vendor/underscore/underscore-min.js', 'vendor/backbone/backbone-min.js'];
const COMPONENTS = [
  'apps/common/main/lib/util/utils.js',
  'apps/common/main/lib/component/BaseView.js',
  'apps/common/main/lib/component/MetricSpinner.js',
];
const VIEWS = [
  'apps/common/main/lib/controller/ReviewChanges.js',
  'apps/documenteditor/main/app/view/ParagraphSettings.js',
  'apps/documenteditor/main/app/view/ParagraphSettingsAdvanced.js',
  'apps/documenteditor/main/app/view/Toolbar.js',
  'apps/documenteditor/main/app/controller/PageLayout.js',
  'apps/documenteditor/main/app/view/FileMenuPanels.js',
  'apps/documenteditor/main/app/controller/Main.js',
];

// The document editor keeps its constants (c_paragraphLinerule and the like) above the module of this file.
const CONSTANTS = 'apps/documenteditor/main/app/controller/DocumentHolder.js';

// 'tree' reads a file as it is on disk, 'commit' as the submodule commit has it.
function source(file, from) {
  if (from === 'tree') return readFileSync(path.join(webAppsRoot, file), 'utf8');
  return execFileSync('git', ['-C', webAppsRoot, 'show', `HEAD:${file}`], { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
}

// --- Stand-ins for the browser side of web-apps ---
// $ gives an element that takes any jQuery call and keeps an id and a value:
// the views tell their spinners apart by el.id. FakeWidget is every widget
// but the spinner: it keeps a value and its data, and takes any other call.
const BROWSER = `
  function fakeElement(id) {
    var element = { id: id || '', value: '' };
    var proxy = new Proxy(function () {}, {
      get: function (target, property) {
        if (property === '0') return element;
        if (property === 'length') return 1;
        if (property === 'find' || property === 'findById') {
          return function (selector) { return fakeElement(String(selector).replace(/^#/, '')); };
        }
        if (property === 'val') {
          return function (value) {
            if (!arguments.length) return element.value;
            element.value = value;
            return proxy;
          };
        }
        if (property === 'hasClass' || property === 'is') return function () { return false; };
        if (property === 'height' || property === 'width') return function () { return 0; };
        if (typeof property === 'symbol') return undefined;
        return function () { return proxy; };
      }
    });
    return proxy;
  }
  window.$ = window.jQuery = function (selector) {
    if (typeof selector === 'function') return selector;
    return fakeElement(typeof selector === 'string' && selector.charAt(0) === '#' ? selector.slice(1) : '');
  };
  window.$.fn = { extend: function () {} };

  // Takes any call and any property: what a view reaches through a widget this script does not use.
  function nothing() {
    return new Proxy(function () {}, {
      get: function (target, property) {
        if (property === 'length') return 0;
        if (property === Symbol.toPrimitive) return function () { return ''; };
        if (typeof property === 'symbol') return undefined;
        return nothing();
      },
      apply: function () { return nothing(); }
    });
  }
  function FakeWidget(options) {
    this.options = options || {};
    this.value = this.options.value;
    this.data = this.options.data || [];
    this.el = { id: '' };
    this.cmpEl = this.$el = fakeElement('');
    var widget = this;
    this.store = new Proxy({
      findWhere: function (where) {
        var found = widget.data.filter(function (item) { return item.value === where.value; })[0];
        return found && { get: function (key) { return found[key]; } };
      }
    }, {
      get: function (target, property) { return property in target ? target[property] : nothing(); }
    });
    return new Proxy(this, {
      get: function (target, property) {
        return (property in target || typeof property === 'symbol') ? target[property] : nothing();
      }
    });
  }
  // Base.prototype.render.call(this) and the like, from a class made with extend: a call that does nothing.
  Object.setPrototypeOf(FakeWidget.prototype, new Proxy({}, {
    get: function (target, property) { return typeof property === 'symbol' ? undefined : function () {}; }
  }));
  FakeWidget.prototype.on = function (name, handler) {
    if (name === 'selected') this.onSelected = handler;
    return this;
  };
  FakeWidget.prototype.isChecked = function () { return this.value === true; };
  FakeWidget.prototype.setDisabled = function (disabled) { this.disabled = disabled; };
  FakeWidget.prototype.setValue = function (value) { this.value = value; };
  FakeWidget.prototype.getValue = function () { return this.value; };
  FakeWidget.prototype.getRawValue = function () { return (this.value === undefined || this.value === null) ? '' : String(this.value); };
  // A class made from a widget class (the toolbar, a dialog): its own code runs, the base does nothing.
  FakeWidget.extend = function (proto) {
    function Widget(options) {
      var widget = FakeWidget.call(this, options);
      if (typeof proto.initialize === 'function') proto.initialize.call(widget, options);
      return widget;
    }
    Widget.prototype = Object.assign(Object.create(FakeWidget.prototype), proto);
    Widget.extend = FakeWidget.extend;
    return Widget;
  };
  // A widget class also takes static calls (Common.UI.Themes.setTheme).
  var FakeClass = new Proxy(FakeWidget, {
    get: function (target, property) {
      return (property in target || typeof property === 'symbol') ? target[property] : function () {};
    }
  });
  function widgetsOver(real) {
    return new Proxy(real, {
      get: function (target, property) { return (property in target || typeof property === 'symbol') ? target[property] : FakeClass; }
    });
  }
  function callsOver(real) {
    return new Proxy(real, {
      get: function (target, property) { return (property in target || typeof property === 'symbol') ? target[property] : function () {}; }
    });
  }

  window.DE = { Views: {}, Controllers: {} };

  // What a module asks for by name: the libraries, an empty template, nothing for a widget file.
  window.define = function (deps, factory) {
    factory.apply(null, deps.map(function (dep) {
      if (dep === 'jquery') return window.$;
      if (dep === 'underscore') return window._;
      if (dep === 'backbone') return window.Backbone;
      if (dep.indexOf('text!') === 0) return '';
      return undefined;
    }));
  };
`;
// After utils.js, BaseView.js and MetricSpinner.js: every other name is a FakeWidget.
const WIDGETS = `
  Common.UI = widgetsOver(Common.UI);
  Common.Views = widgetsOver({});
  Common.Collections = widgetsOver({});
  var stored = {};
  var notified = [];
  Common.NotificationCenter = { on: function () {}, trigger: function (name) { notified.push(name); } };
  Common.localStorage = callsOver({
    getItem: function (name) { return name in stored ? stored[name] : null; },
    setItem: function (name, value) { stored[name] = String(value); },
    getBool: function (name, def) { return name in stored ? stored[name] === '1' : !!def; },
    itemExists: function (name) { return name in stored; }
  });
  Common.Locale = callsOver({ isCurrentLanguageRtl: function () { return false; } });
  Backbone.Controller = function () {};
  Backbone.Controller.extend = function (proto) {
    function Controller() {}
    Controller.prototype = proto;
    return Controller;
  };
`;

// --- The editor session, inside the vm ---
const SESSION = `
  var Metric = Common.Utils.Metric;
  var api = AscTest.Editor;
  ['put_PrLineSpacing', 'put_LineSpacingBeforeAfter', 'paraApply', 'UpdateParagraphProp', 'sync_PrPropCallback'].forEach(function (name) {
    api[name] = Asc.asc_docs_api.prototype[name];
  });
  api.sync_ParaSpacingLine = function () {};
  api.Update_ParaInd = function () {};
  api.sync_PrAlignCallBack = function () {};
  api.macros = { GetData: function () { return ''; } };
  var rulerUnits = null;
  api.asc_SetDocumentUnits = function (value) { rulerUnits = value; };

  var panel, toolbar, layout, settings;
  var main = Object.create(DE.Controllers.Main.prototype);
  main.api = api;
  main.appOptions = {};
  main.getApplication = function () {
    return { getController: function (name) {
      if (name === 'RightMenu') return { updateMetricUnit: function () { panel.updateMetricUnit(); } };
      if (name === 'Toolbar') return callsOver({ controllers: { pageLayout: layout }, getView: function () { return toolbar; } });
      return nothing();
    } };
  };

  // Starts the editor with these settings saved: they go through the start-up code of Main.js.
  function start(saved) {
    stored = saved;
    notified = [];
    main.applyModeCommonElements();
    panel = new DE.Views.ParagraphSettings();
    panel.setApi(api);
    toolbar = new DE.Views.Toolbar();
    // The harness skips localization, including DE.Views.Toolbar.txtAutoText.
    toolbar.txtAutoText = 'Auto';
    toolbar.applyLayout({ isEdit: true });
    toolbar.updateMetricUnit();
    layout = new DE.Controllers.PageLayout();
    layout.onLaunch(toolbar);
    layout.onAppReady({});
    layout.api = api;
    settings = new DE.Views.FileMenuPanels.Settings({ menu: { fireEvent: function () {} } });
    settings.render(fakeElement(''));
    settings.mode = { isEdit: true };
    main.unitsChanged();
  }

  // The document: one paragraph with the cursor in it, spacing and indents in twips as a docx has them.
  function newParagraph(twips, rule = Asc.linerule_Exact) {
    function mm(value) { return value * 25.4 / 1440; }
    doc.RemoveFromContent(0, doc.GetElementsCount(), false);
    var paragraph = addParagraph('Text');
    paragraph.SetParagraphSpacing({ Before: mm(twips.before), After: mm(twips.after), Line: rule === Asc.linerule_Auto ? twips.line : mm(twips.line), LineRule: rule });
    paragraph.SetParagraphIndent({ Left: mm(twips.left), Right: mm(twips.right), FirstLine: mm(twips.first || 0) });
    recalculate();
    paragraph.Document_SetThisElementCurrent(true);
  }
  // What the editor sends the interface for the paragraph under the cursor.
  function selectedProps() {
    api.SelectedObjectsStack = [];
    api.UpdateParagraphProp(doc.GetCalculatedParaPr());
    return api.SelectedObjectsStack[0].Value;
  }
  function refresh() {
    panel.ChangeSettings(selectedProps());
    layout.ChangeSettingsPara(selectedProps());
  }
  function openDialog() {
    var dialog = new DE.Views.ParagraphSettingsAdvanced({ paragraphProps: selectedProps(), api: api, tableStylerRows: 2, tableStylerColumns: 1 });
    dialog.render();
    dialog.afterRender();
    return dialog;
  }
  function fieldsOf(view) {
    var fields = {
      before: view.numSpacingBefore.getValue(),
      after: view.numSpacingAfter.getValue(),
      left: view.numIndentsLeft.getValue(),
      right: view.numIndentsRight.getValue()
    };
    // The Layout tab has no line spacing field.
    if (view !== toolbar) fields.line = view.numLineHeight.getValue();
    return fields;
  }
  function type(view, typed) {
    if (typed.before !== undefined) view.numSpacingBefore.setValue(typed.before);
    if (typed.after !== undefined) view.numSpacingAfter.setValue(typed.after);
    if (typed.line !== undefined && view !== toolbar) view.numLineHeight.setValue(typed.line);
    if (typed.left !== undefined) view.numIndentsLeft.setValue(typed.left);
    if (typed.right !== undefined) view.numIndentsRight.setValue(typed.right);
  }
  function save() { return new AscCommonWord.BinaryFileWriter(doc).Write(); }

  // One paragraph, shown and edited in the panel, the dialog or the Layout tab:
  // the fields before typing and the saved document after it.
  function edit(surface, twips, typed, rule) {
    newParagraph(twips, rule);
    refresh();
    var view = panel;
    if (surface === 'layout') view = toolbar;
    if (surface === 'dialog') view = openDialog();
    var shown = fieldsOf(view);
    type(view, typed);
    if (surface === 'dialog') api.paraApply(view.getSettings().paragraphProps);
    return { shown: shown, saved: save() };
  }

  function trackedSpacing(rule) {
    var review = Object.create(Common.Controllers.ReviewChanges.prototype);
    review._state = { docProtection: {} };
    review.appConfig = {};
    review.userCollection = callsOver({});
    review.dateToLocaleTimeString = function () { return ''; };
    Common.Models = { ReviewChange: function (data) { return data; } };
    Common.UI.ExternalUsers = callsOver({});
    Common.UI.getId = function () { return 'id'; };
    var value = callsOver({
      Get_IndLeft: () => 12.7,
      Get_SpacingBefore: () => 25.4 / 12,
      Get_SpacingAfter: () => 25.4 / 6,
      Get_SpacingLine: () => rule === Asc.linerule_Auto ? 1.5 : 25.4 / 4,
      Get_SpacingLineRule: () => rule
    });
    var item = callsOver({
      get_Type: () => Asc.c_oAscRevisionsChangeType.ParaPr,
      get_Value: () => value,
      get_UserName: () => 'Reviewer',
      get_LockUserId: () => null
    });
    return review.readSDKChange([item])[0].changetext;
  }

  // A spacing field shows each saved value and gets the number it shows typed
  // again: how many values come back as other twips. fromMM and toMM are the
  // names of the Metric functions the spacing fields use.
  function retype(lastTwips, unitName, fromMM, toMM) {
    var spinner = new Common.UI.MetricSpinner({ el: fakeElement('retype'), step: .01, defaultUnit: 'cm', maxValue: 55.88, minValue: 0, value: '' });
    spinner.setDefaultUnit(unitName);
    var changed = 0;
    for (var twips = 0; twips <= lastTwips; ++twips) {
      spinner.setValue(Metric[fromMM](twips * 25.4 / 1440), true);
      var typed = String(spinner.getNumberValue());
      spinner.setValue('', true);
      spinner.setValue(typed, true);
      if (AscCommon.BinaryCommonWriter.prototype.mmToTwips(Metric[toMM](spinner.getNumberValue())) !== twips) ++changed;
    }
    return changed;
  }
`;

function openSession(from, root = sdkjsRoot) {
  const run = openWordEditor(root);
  run(BROWSER);
  for (const file of LIBRARIES) run(source(file, 'tree'));
  for (const file of COMPONENTS) run(source(file, from));
  run(WIDGETS);
  const constants = source(CONSTANTS, from);
  run(constants.slice(0, constants.indexOf('define(')));
  for (const file of VIEWS) run(source(file, from));
  run(SESSION);
  return run;
}

// A second editor reads what the first one saved.
const reader = openWordEditor(sdkjsRoot);
reader('AscTest.Editor.macros = { SetData: function () {}, GetData: function () { return ""; } };');
function twipsOf(saved) {
  reader(`var saved = ${JSON.stringify(saved)};`);
  return reader(`
    doc.RemoveFromContent(0, doc.GetElementsCount(), false);
    new AscCommonWord.BinaryFileReader(doc, {}).Read(saved);
    (function () {
      function twips(mm) { return Math.round(mm * 1440 / 25.4 * 1000) / 1000; }
      var pr = doc.GetElement(0).Pr;
      return {
        before: twips(pr.Spacing.Before), after: twips(pr.Spacing.After), line: pr.Spacing.LineRule === Asc.linerule_Auto ? pr.Spacing.Line : twips(pr.Spacing.Line),
        rule: pr.Spacing.LineRule,
        left: twips(pr.Ind.Left), right: twips(pr.Ind.Right),
        ...(pr.Ind.FirstLine ? { first: twips(pr.Ind.FirstLine) } : {})
      };
    })();
  `);
}

const results = [];
function check(name, ok, detail) {
  results.push(ok);
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : ` (${detail})`}`);
}
// Compared by value with the keys in order: the vm and this script have their own Object.
function canonical(value) {
  return JSON.stringify(value, (key, item) => (
    item && typeof item === 'object' && !Array.isArray(item)
      ? Object.fromEntries(Object.keys(item).sort().map((name) => [name, item[name]]))
      : item
  ));
}
function same(name, actual, expected) {
  const a = canonical(actual);
  const e = canonical(expected);
  check(name, a === e, `got ${a}, expected ${e}`);
}

const CM = 0;
const PT = 1;
const INCH = 2;
const UNIT_NAMES = ['cm', 'pt', 'inch'];
const SURFACES = ['panel', 'dialog', 'layout'];
// 6 pt before, 12 pt after, 18 pt exactly, 0.5" left, 0.25" right.
const PARAGRAPH = { before: 120, after: 240, line: 360, left: 720, right: 360 };
// What a user types into a field of each unit.
const TYPED = {
  [CM]: { before: '0.42', after: '0.21', line: '0.5', left: '1.25', right: '0.5' },
  [PT]: { before: '12', after: '6', line: '14', left: '36', right: '18' },
  [INCH]: { before: '0.17', after: '0.08', line: '0.2', left: '0.5', right: '0.25' },
};

const upstream = openSession('commit');
const patched = openSession('tree');
const LEAST = 0;
const AUTO = 1;
const EXACT = 2;
function editIn(run, surface, typed, rule = EXACT) {
  const paragraph = rule === AUTO ? { ...PARAGRAPH, line: 1.5 } : PARAGRAPH;
  const args = [surface, paragraph, typed, rule];
  const result = run(`edit(...${JSON.stringify(args)})`);
  return { shown: result.shown, twips: twipsOf(result.saved) };
}
function startIn(run, saved) {
  run(`start(${JSON.stringify(saved)})`);
}

// --- 1. The new setting left alone: nothing changes ---
const upstreamResults = {};
for (const unit of [CM, PT, INCH]) {
  startIn(upstream, { 'de-settings-unit': String(unit) });
  startIn(patched, { 'de-settings-unit': String(unit) });
  upstreamResults[unit] = {};
  for (const surface of SURFACES) {
    const before = editIn(upstream, surface, TYPED[unit]);
    const after = editIn(patched, surface, TYPED[unit]);
    upstreamResults[unit][surface] = before;
    same(`setting untouched, ${UNIT_NAMES[unit]}, ${surface}: fields as before the patch`, after.shown, before.shown);
    same(`setting untouched, ${UNIT_NAMES[unit]}, ${surface}: saved twips as before the patch`, after.twips, before.twips);
  }
  // A value typed with its unit into a field of another unit, as the spinner already allows.
  const withUnit = { before: '6 pt', after: '0.5 cm', left: '36 pt' };
  same(`setting untouched, ${UNIT_NAMES[unit]}: a value typed with its unit saves as before the patch`,
    editIn(patched, 'panel', withUnit).twips, editIn(upstream, 'panel', withUnit).twips);
}
same('upstream, centimeters: 0.42 cm before saves 238 twips', upstreamResults[CM].panel.twips.before, 238);
same('upstream, points: 12 pt before saves 240 twips', upstreamResults[PT].panel.twips.before, 240);
startIn(upstream, { 'de-settings-unit': String(CM) });
same('upstream, centimeters: "12 pt" typed into the field saves 240 twips', editIn(upstream, 'panel', { before: '12 pt' }).twips.before, 240);

startIn(patched, { 'de-settings-unit': '0', 'de-settings-spacing-pt': '0' });
same('explicitly off: follows centimeters', editIn(patched, 'panel', TYPED[CM]), upstreamResults[CM].panel);

// --- 2. Another unit for the paragraph spacing ---
const SPLITS = [
  { general: CM, spacing: PT, shown: { before: '6 pt', after: '12 pt', line: '18 pt', left: '1.27 cm', right: '0.64 cm' } },
  { general: INCH, spacing: PT, shown: { before: '6 pt', after: '12 pt', line: '18 pt', left: '0.5 "', right: '0.25 "' } },
];
for (const split of SPLITS) {
  const label = `measurement ${UNIT_NAMES[split.general]}, spacing ${UNIT_NAMES[split.spacing]}`;
  startIn(patched, { 'de-settings-unit': String(split.general), 'de-settings-spacing-pt': '1' });
  for (const surface of SURFACES) {
    // Each field gets what a user would type in its unit.
    const typed = {
      before: TYPED[split.spacing].before, after: TYPED[split.spacing].after, line: TYPED[split.spacing].line,
      left: TYPED[split.general].left, right: TYPED[split.general].right,
    };
    const result = editIn(patched, surface, typed);
    const expectedShown = { ...split.shown };
    if (surface === 'layout') delete expectedShown.line;
    same(`${label}, ${surface}: spacing fields in ${UNIT_NAMES[split.spacing]}, indents in ${UNIT_NAMES[split.general]}`, result.shown, expectedShown);
    const spacingAlone = upstreamResults[split.spacing][surface].twips;
    const generalAlone = upstreamResults[split.general][surface].twips;
    same(`${label}, ${surface}: spacing saves the twips upstream saves with ${UNIT_NAMES[split.spacing]} as its only unit`,
      [result.twips.before, result.twips.after, result.twips.line], [spacingAlone.before, spacingAlone.after, spacingAlone.line]);
    same(`${label}, ${surface}: indents save the twips upstream saves with ${UNIT_NAMES[split.general]} as its only unit`,
      [result.twips.left, result.twips.right], [generalAlone.left, generalAlone.right]);
  }
}
startIn(patched, { 'de-settings-unit': String(CM), 'de-settings-spacing-pt': '1' });
const pointsTyped = editIn(patched, 'panel', { before: '12', after: '6', line: '15' }).twips;
same('measurement cm, spacing pt: 12 pt before, 6 pt after and 15 pt exactly save 240, 120 and 300 twips',
  [pointsTyped.before, pointsTyped.after, pointsTyped.line], [240, 120, 300]);
same('measurement cm, spacing pt: the ruler gets millimeters', patched('rulerUnits === Asc.c_oAscDocumentUnits.Millimeter'), true);

// Both sessions use the same SDK. Check the actual saved twips in each mode.
for (const surface of ['panel', 'dialog']) {
  for (const rule of [EXACT, LEAST]) {
    // The stub does not dispatch SDK callbacks after an edit. Start with
    // fresh view state so reusing the same line height cannot skip a refresh.
    startIn(upstream, { 'de-settings-unit': String(PT) });
    startIn(patched, { 'de-settings-unit': String(CM), 'de-settings-spacing-pt': '1' });
    const baseline = editIn(upstream, surface, { line: '12' }, rule);
    const mixed = editIn(patched, surface, { line: '12' }, rule);
    const label = surface + (rule === EXACT ? ' exact' : ' at least');
    same(label + ': 12 pt with point rulers', baseline.twips.line, 240);
    same(label + ': 12 pt with centimeter rulers', mixed.twips.line, 240);
    same(label + ': same spacing with either ruler', mixed.twips, baseline.twips);
    same(label + ': line rule and unit', [mixed.twips.rule, mixed.shown.line], [rule, '18 pt']);
  }
  const multiple = editIn(patched, surface, { line: '2' }, AUTO);
  same(surface + ': multiple is a factor', [multiple.shown.line, multiple.twips.rule, multiple.twips.line], ['1.5', AUTO, 2]);
}
for (const rule of [EXACT, LEAST, AUTO]) {
  const text = patched(`trackedSpacing(${rule})`);
  const values = text.match(/[\d.]+ (?:pt|cm)/g);
  const spacing = rule === AUTO ? [] : ['18.00 pt'];
  same('tracked spacing, rule ' + rule, values, ['1.27 cm', ...spacing, '6.00 pt', '12.00 pt']);
  if (rule === AUTO) same('tracked multiple', text.includes('multiple 1.5'), true);
}

if (!patched('typeof Metric.setSpacingMetric === "function"')) {
  console.log('FAIL missing paragraph spacing preference. Apply web-apps patches first.');
  process.exit(1);
}

// Drop caps deliberately subtract 0.001 mm. Keep truncating genuine fractions.
for (const rule of [EXACT, LEAST]) {
  const stored = patched(`(function () {
    const paragraph = doc.GetElement(0);
    const mm = 12 * 25.4 / 72;
    return [mm, mm - 0.001, mm + 0.01].map(function (line) {
      paragraph.Set_Spacing({ Line: line, LineRule: ${rule} }, false);
      return AscCommon.MMToTwips(paragraph.Pr.Spacing.Line);
    });
  })()`);
  same('rule ' + rule + ': distinguish roundoff from fractional twips', stored, [240, 239, 240]);
}

const spacingKey = 'DE.Views.FileMenuPanels.Settings.txtSpacingInPt';
function spacingLabel(language) {
  const file = 'apps/documenteditor/main/locale/' + language + '.json';
  return JSON.parse(source(file, 'tree'))[spacingKey]?.trim();
}
const english = spacingLabel('en');
for (const language of ['de', 'es', 'fr', 'it', 'ja', 'pt', 'ru', 'uk', 'zh']) {
  const label = spacingLabel(language);
  check(language + ': localized spacing setting', Boolean(label && label !== english), label);
}

// --- 3. Spinner and Metric conversion only, before sdkjs applies line spacing ---
// Every twips value up to the 55.88 cm of the fields.
const LAST_TWIPS = 31680;
startIn(patched, { 'de-settings-unit': String(CM), 'de-settings-spacing-pt': '1' });
same('spacing in points: every value up to 22" shown and typed again converts to the same twips',
  patched(`retype(${LAST_TWIPS}, Metric.getSpacingMetricName(), 'fnRecalcSpacingFromMM', 'fnRecalcSpacingToMM')`), 0);
for (const unit of [CM, PT, INCH]) {
  startIn(upstream, { 'de-settings-unit': String(unit) });
  startIn(patched, { 'de-settings-unit': String(unit) });
  const before = upstream(`retype(${LAST_TWIPS}, Metric.getCurrentMetricName(), 'fnRecalcFromMM', 'fnRecalcToMM')`);
  same(`setting untouched, ${UNIT_NAMES[unit]}: ${before} of ${LAST_TWIPS + 1} values change when typed again, as before the patch`,
    patched(`retype(${LAST_TWIPS}, Metric.getSpacingMetricName(), 'fnRecalcSpacingFromMM', 'fnRecalcSpacingToMM')`), before);
}

// --- 4. The setting in File > Advanced settings ---
startIn(patched, { 'de-settings-unit': String(CM) });
patched(`newParagraph(${JSON.stringify(PARAGRAPH)}); refresh(); settings.updateSettings();`);
const original = twipsOf(patched('save()'));
same('original paragraph', original, { ...PARAGRAPH, rule: EXACT });
same('checkbox off by default', patched('settings.chSpacingPt.isChecked()'), false);
patched('notified = []; settings.applySettings();');
same('unchanged settings send no units event', patched('notified.includes("settings:unitschanged")'), false);

function applySetting(action) {
  patched('settings.updateSettings(); notified = [];');
  patched(action);
  patched('settings.applySettings();');
  same(action + ' sends one event', patched('notified.filter(name => name === "settings:unitschanged").length'), 1);
  patched('main.unitsChanged();');
  same(action + ' preserves stored spacing and indents', twipsOf(patched('save()')), original);
}
applySetting('settings.chSpacingPt.setValue(true)');
same('preference stored separately', patched('[stored["de-settings-unit"], stored["de-settings-spacing-pt"]]'), ['0', '1']);
same('open panel switches spacing only', patched('fieldsOf(panel)'), SPLITS[0].shown);
same('dialog on the same paragraph', patched('fieldsOf(openDialog())'), SPLITS[0].shown);

// The source of truth is the paragraph, not the rounded spinner text.
const after = patched('fieldsOf(toolbar)');
same('Layout spacing uses the original millimeters', [after.before, after.after], ['6 pt', '12 pt']);
same('Layout indents stay in cm', [after.left, after.right], ['1.27 cm', '0.64 cm']);

function selectUnit(unit) {
  applySetting(`settings.cmbUnit.setValue(${unit}); settings.cmbUnit.onSelected(settings.cmbUnit, {value: ${unit}})`);
  same('checkbox disabled only for pt', patched('settings.chSpacingPt.disabled'), unit === PT);
  same('preference retained', patched('stored["de-settings-spacing-pt"]'), '1');
}
selectUnit(PT);
same('Paragraph panel reads the original measurements when switching from cm to pt',
  patched('[panel.numIndentsLeft.getValue(), panel.numIndentsRight.getValue()]'), ['36 pt', '18 pt']);
same('Layout converts indents from the paragraph, not rounded centimeters',
  patched('[toolbar.numIndentsLeft.getValue(), toolbar.numIndentsRight.getValue()]'), ['36 pt', '18 pt']);
selectUnit(INCH);
same('spacing stays in pt, indents in inches', patched('fieldsOf(panel)'), SPLITS[1].shown);
applySetting('settings.chSpacingPt.setValue(false)');
same('spacing follows inches again', patched('fieldsOf(panel)'), upstreamResults[INCH].panel.shown);
same('option stored off', patched('stored["de-settings-spacing-pt"]'), '0');

// The editor can send the selection before Toolbar.createDelayedElements sets its units.
startIn(patched, { 'de-settings-unit': String(CM), 'de-settings-spacing-pt': '1' });
patched(`
  toolbar.numSpacingBefore.setDefaultUnit('cm');
  toolbar.numSpacingAfter.setDefaultUnit('cm');
  newParagraph(${JSON.stringify(PARAGRAPH)});
  refresh();
  toolbar.updateMetricUnit();
`);
const reopened = patched('fieldsOf(toolbar)');
same('Layout handles a selection before delayed unit setup', [reopened.before, reopened.after], ['6 pt', '12 pt']);

for (const [unit, expected] of [[INCH, ['0.5 "', '0.25 "']], [PT, ['36 pt', '18 pt']]]) {
  startIn(patched, { 'de-settings-unit': String(unit), 'de-settings-spacing-pt': '1' });
  patched(`
    toolbar.numIndentsLeft.setDefaultUnit('cm');
    toolbar.numIndentsRight.setDefaultUnit('cm');
    newParagraph(${JSON.stringify(PARAGRAPH)});
    refresh();
    toolbar.updateMetricUnit();
  `);
  const shown = patched('fieldsOf(toolbar)');
  same('Layout indents before delayed setup in ' + UNIT_NAMES[unit], [shown.left, shown.right], expected);
  same('Delayed setup keeps the paragraph intact in ' + UNIT_NAMES[unit],
    twipsOf(patched('save()')), { ...PARAGRAPH, rule: EXACT });
}

for (const unit of [CM, INCH]) {
  startIn(patched, { 'de-settings-unit': String(unit) });
  patched(`newParagraph(${JSON.stringify(PARAGRAPH)}); refresh();`);
  for (const enabled of [true, false, true]) {
    applySetting(`settings.chSpacingPt.setValue(${enabled})`);
    patched('refresh()');
    const shown = patched('fieldsOf(toolbar)');
    const expected = patched('fieldsOf(panel)');
    same(`Layout after switching from ${UNIT_NAMES[unit]}, points ${enabled}`,
      [shown.before, shown.after], [expected.before, expected.after]);
  }
  patched(`
    layout._state.LineSpacingBefore = null;
    layout._state.LineSpacingAfter = -1;
    main.unitsChanged();
  `);
  same('mixed and automatic spacing survive a unit change',
    patched('[toolbar.numSpacingBefore.getValue(), toolbar.numSpacingAfter.getNumberValue()]'), ['', -1]);
}

// A hanging indent is already included in the left edge cached by the panel.
for (const first of [360, -360]) {
  startIn(patched, { 'de-settings-unit': String(CM) });
  const input = { ...PARAGRAPH, left: 1080, first };
  patched(`newParagraph(${JSON.stringify(input)}); refresh(); settings.updateSettings();`);
  patched('settings.cmbUnit.setValue(' + PT + '); settings.applySettings(); main.unitsChanged();');
  same('Paragraph panel in points, first line ' + first,
    patched('[panel.numIndentsLeft.getValue(), panel.numIndentsRight.getValue(), panel.numSpecialBy.getValue()]'),
    [first < 0 ? '36 pt' : '54 pt', '18 pt', '18 pt']);
  same('Unit change preserves the signed first line ' + first,
    twipsOf(patched('save()')), { ...input, rule: EXACT });
}
patched(`
  var mixed = selectedProps();
  mixed.get_Ind = function () { return null; };
  panel.ChangeSettings(mixed);
  settings.updateSettings();
  settings.cmbUnit.setValue(${INCH});
  settings.applySettings();
  main.unitsChanged();
`);
same('Mixed paragraph indents stay blank on a unit change',
  patched('[panel.numIndentsLeft.getValue(), panel.numIndentsRight.getValue(), panel.numSpecialBy.getValue()]'),
  ['', '', '']);

// Absolute expectations independent of the editor used for the comparison.
for (const rule of [LEAST, EXACT]) {
  startIn(patched, { 'de-settings-unit': String(INCH), 'de-settings-spacing-pt': '1' });
  for (const points of [6, 9.15, 12, 14, 14.5, 15, 18.75, 24, 36]) {
    const saved = editIn(patched, 'panel', { line: String(points) }, rule).twips;
    same(`rule ${rule}, ${points} pt in Editor.bin`, saved.line, Math.round(points * 20));
    same(`stored line rule for ${points} pt, expected ${rule}`, saved.rule, rule);
  }
}

if (process.argv[4]) {
  const legacy = openSession('commit', process.argv[4]);
  startIn(legacy, { 'de-settings-unit': String(PT) });
  for (const rule of [LEAST, EXACT]) {
    const saved = legacy(`newParagraph(${JSON.stringify(PARAGRAPH)}, ${rule}); refresh(); save()`);
    const initial = twipsOf(saved);
    same('legacy binary keeps its input rule ' + rule, initial.rule, rule);
    startIn(patched, { 'de-settings-unit': String(CM) });
    patched(`
      doc.RemoveFromContent(0, doc.GetElementsCount(), false);
      new AscCommonWord.BinaryFileReader(doc, {}).Read(${JSON.stringify(saved)});
      doc.History.Clear();
      doc.GetElement(0).Document_SetThisElementCurrent(true);
      refresh();
      settings.updateSettings();
      settings.chSpacingPt.setValue(true);
      settings.applySettings();
      main.unitsChanged();
      api.paraApply(openDialog().getSettings().paragraphProps);
    `);
    same('legacy binary retained after toggling and accepting the dialog, rule ' + rule,
      twipsOf(patched('save()')), initial);
  }
}

// Switching the display must not reapply rounded fields to the paragraph.
for (const rule of [LEAST, EXACT, AUTO]) {
  startIn(patched, { 'de-settings-unit': '0' });
  const entry = rule === AUTO ? '1.75' : '0.47';
  const saved = editIn(patched, 'panel', { line: entry }, rule).twips;
  for (const checked of [true, false]) {
    patched(`settings.updateSettings(); settings.chSpacingPt.setValue(${checked}); settings.applySettings(); main.unitsChanged();`);
    same(`rule ${rule}, checkbox ${checked}: no change after editing`, twipsOf(patched('save()')), saved);
  }
}

// --- 5. The other editors share Common.Utils.Metric and never set the spacing unit ---
const SWEEP = `(function () {
  var out = [];
  [0, 1, 2].forEach(function (unit) {
    Common.Utils.Metric.setCurrentMetric(unit);
    for (var value = 0; value <= 600; value += 0.37) out.push(Common.Utils.Metric.fnRecalcToMM(value), Common.Utils.Metric.fnRecalcFromMM(value));
    out.push(Common.Utils.Metric.fnRecalcToMM(null), Common.Utils.Metric.fnRecalcToMM(undefined), Common.Utils.Metric.getCurrentMetricName());
  });
  return out;
})()`;
startIn(patched, { 'de-settings-unit': String(CM), 'de-settings-spacing-pt': '1' });
same('fnRecalcToMM and fnRecalcFromMM: as before the patch in the three units, whatever the spacing unit', patched(SWEEP), upstream(SWEEP));

// The pinned submodule predates the PR's Metric suite.
same('null and undefined pass through', patched('Metric.fnRecalcSpacingToMM(null) === null && Metric.fnRecalcSpacingToMM(undefined) === undefined'), true);
patched('Metric.setSpacingMetric(undefined); Metric.setCurrentMetric(0);');
same('undefined restores the current unit', patched('Metric.getSpacingMetricName()'), 'cm');
for (const unit of [CM, PT, INCH]) {
  patched(`Metric.setSpacingMetric(${unit})`);
  same('spacing round trip in ' + UNIT_NAMES[unit], patched('Metric.fnRecalcSpacingFromMM(Metric.fnRecalcSpacingToMM(6))'), 6);
}

const failed = results.filter((ok) => !ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
if (failed > 0) {
  console.log('Are both patch series applied? node scripts/apply-patches.mjs apply');
  process.exit(1);
}
