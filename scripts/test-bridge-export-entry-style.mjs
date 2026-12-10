// Checks that the style that trims the format panels of Save As and Export
// (editor-patches.js) ends up in the editor document, not in the about:blank
// the frame starts with: the window object is kept across that navigation, so
// a style put into about:blank is lost with it and the "already styled" flag
// must not be set. Save As lists no PDF: only Export writes one.
//
// Run: node scripts/test-bridge-export-entry-style.mjs [path/to/bridge.js]
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { check, finish, loadBridge, projectRoot } from './bridge-test-harness.mjs';

const results = [];
const bridge = await loadBridge();

const intervals = new Set();
bridge.sandbox.setInterval = (fn, ms) => {
  const timer = setInterval(fn, ms);
  intervals.add(timer);
  return timer;
};
bridge.sandbox.clearInterval = (timer) => { intervals.delete(timer); clearInterval(timer); };

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function loadStyleBlock() {
  const marker = '          if (!win._eoSaveAsPanelStyled) {';
  const start = source.indexOf(marker);
  const end = source.indexOf('\n          }\n', start);
  if (start < 0 || end < 0) throw new Error('editor-patches.js: cannot find the style block of the format panels');
  bridge.run('window._installExportEntryStyle = function(win) {\n' + source.slice(start, end + 12) + '};');
  return bridge.sandbox._installExportEntryStyle;
}

class FakeDocument {
  constructor() {
    this.styles = [];
    this.head = { appendChild: (node) => this.styles.push(node) };
  }
  createElement(tag) { return { tagName: tag, textContent: '' }; }
  hasRule(selector) { return this.styles.some((style) => style.textContent.includes(selector)); }
  // Every selector of the rules that hide what they select.
  hiddenSelectors() {
    const text = this.styles.map((style) => style.textContent).join('\n');
    const rules = text.split('}').filter((rule) => rule.includes('display: none'));
    return rules.flatMap((rule) => rule.split('{')[0].split(',').map((selector) => selector.trim()));
  }
}

class FakeWindow {
  constructor() {
    this.document = new FakeDocument();
    this._eoLog = (...args) => bridge.logs.push(args.join(' '));
  }
  // The frame leaves about:blank for the editor page: same window object,
  // new document, and the SDK comes up on it.
  navigateToEditor() {
    this.document = new FakeDocument();
    this.Asc = { editor: {} };
  }
}

const source = (await readFile(path.join(projectRoot, 'src/editor-patches.js'), 'utf8')).replace(/\r\n/g, '\n');
const install = loadStyleBlock();

const win = new FakeWindow();
const blank = win.document;
install(win);
// Long enough for several ticks of the 50 ms timer while about:blank is up.
await sleep(200);
win.navigateToEditor();
const editor = win.document;
await sleep(200);

const hidden = editor.hiddenSelectors();
// A selector that hides a tile by its format, not every tile but some.
const hidesTile = (panel, format) => hidden.some((selector) => selector.startsWith(panel) &&
  !selector.includes(':not(') && selector.includes('[format="' + format + '"]'));
check(results, 'the editor document trims the Save As panel', editor.hasRule('#panel-saveas .format-item'),
  editor.styles.length + ' style(s) in the editor, ' + blank.styles.length + ' in about:blank');
check(results, '... and the Export panel, in the same style',
  editor.styles.length === 1 && editor.hasRule('#panel-savecopy .format-item'), String(editor.styles.length));
check(results, 'Save As hides the PDF tile', hidesTile('#panel-saveas', 513), hidden.join(' | '));
check(results, 'Export keeps it', !hidesTile('#panel-savecopy', 513), hidden.join(' | '));
check(results, 'both keep the ODF tiles', [67, 259, 131].every((format) =>
  !hidesTile('#panel-saveas', format) && !hidesTile('#panel-savecopy', format)));
check(results, 'the old Download As entry is not forced visible', !editor.hasRule('#fm-btn-download'));
check(results, 'about:blank gets no style', blank.styles.length === 0, String(blank.styles.length));
check(results, 'the flag is set once the style is in', win._eoSaveAsPanelStyled === true);

const installedLines = bridge.logs.filter((line) => line.startsWith('[EO] Save As and Export panel style installed'));
check(results, 'the install is logged once', installedLines.length === 1, String(installedLines.length));

// A second pass on the same window adds nothing.
install(win);
await sleep(200);
check(results, 'a second pass adds no style', editor.styles.length === 1, String(editor.styles.length));

for (const timer of intervals) clearInterval(timer);
bridge.stopTimers();
finish(results);
