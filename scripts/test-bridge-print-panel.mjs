// Checks what editor-patches.js does to the print panel (File > Print) of the
// editors: on Linux it hides the rows the print dialog of the desktop covers
// and enables the Print button, which web-apps only does once a printer is
// picked; on Windows it hands the printer list to every editor, the PDF
// editor included.
//
// Run: node scripts/test-bridge-print-panel.mjs [path/to/bridge.js]
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { check, finish, loadBridge, projectRoot } from './bridge-test-harness.mjs';

const results = [];
const source = (await readFile(path.join(projectRoot, 'src/editor-patches.js'), 'utf8')).replace(/\r\n/g, '\n');
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function between(startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  const end = source.indexOf(endMarker, start);
  if (start < 0 || end < 0) throw new Error('editor-patches.js: cannot find ' + startMarker.trim());
  return source.slice(start, end + endMarker.length);
}

// The helpers of the print panel, the block that styles it and the block
// that hooks the File menu, as one function of the editor frame.
const helpers = between('    function _isPdfEditorFrame(win) {', '    function injectBridgeDeep(win) {')
  .replace('    function injectBridgeDeep(win) {', '');
const styleBlock = source.includes('win._eoPrintPanelStyled')
  ? between('          if (!win._eoPrintPanelStyled && _isLinuxFrame(win)) {', '\n          }\n')
  : '';
const hookBlock = between(
  '          // Supply printer list to print preview panel',
  'setTimeout(function() { clearInterval(printSetupInterval); }, 30000);'
);

// A bridge on `platform` whose backend lists `printers`.
async function patchedBridge(platform, printers) {
  const bridge = await loadBridge({
    platform,
    invoke: { list_printers: typeof printers === 'function' ? printers : () => JSON.stringify(printers || []) },
  });
  const intervals = new Set();
  bridge.sandbox.setInterval = (fn, ms) => {
    const timer = setInterval(fn, ms);
    intervals.add(timer);
    return timer;
  };
  bridge.sandbox.clearInterval = (timer) => { intervals.delete(timer); clearInterval(timer); };
  bridge.run('window._patchPrintPanel = function(win) {\n' + helpers + styleBlock + hookBlock + '\n};');
  bridge.stop = () => {
    for (const timer of intervals) clearInterval(timer);
    bridge.stopTimers();
  };
  return bridge;
}

class FakeButton {
  constructor() { this.disabled = true; }
  setDisabled(disabled) { this.disabled = disabled; }
}

// An editor frame with its app under `nameSpace` (DE, SSE, PE or PDFE), the
// File menu and the print panel with its buttons, as web-apps builds them.
function editorFrame(bridge, platform, nameSpace, pathname) {
  const styles = [];
  const shown = [];
  const view = nameSpace === 'SSE'
    ? { btnsPrint: [new FakeButton(), new FakeButton()] }
    : { btnPrint: new FakeButton() };
  // web-apps disables the Print buttons as the panel shows without a printer
  // picked (onPrinterSelected).
  view.show = function() {
    (this.btnsPrint || [this.btnPrint]).forEach((button) => button.setDisabled(true));
    return this;
  };
  // The title-bar button asks the left menu for the panel; File > Print
  // shows the panel itself. Both end in the view's show().
  const leftMenu = {
    showMenu(tag) {
      shown.push(tag);
      if (tag === 'file:printpreview') view.show();
      return 'shown ' + tag;
    },
  };
  const controllers = {
    LeftMenu: { mode: {}, leftMenu },
    Print: { printSettings: view },
  };
  const win = {
    navigator: { platform },
    location: { pathname },
    Asc: { editor: {} },
    document: {
      head: { appendChild: (node) => styles.push(node) },
      createElement: (tag) => ({ tagName: tag, textContent: '' }),
    },
    _eoLog: (...args) => bridge.logs.push(args.join(' ')),
    nativeMessages: [],
    on_native_message(command, param) { this.nativeMessages.push([command, param]); },
  };
  win[nameSpace] = { getController: (name) => controllers[name] };
  const buttons = () => view.btnsPrint || [view.btnPrint];
  return { win, styles, shown, leftMenu, buttons, view };
}

const editors = [
  ['DE', '/web-apps/apps/documenteditor/main/index.html'],
  ['SSE', '/web-apps/apps/spreadsheeteditor/main/index.html'],
  ['PE', '/web-apps/apps/presentationeditor/main/index.html'],
  ['PDFE', '/web-apps/apps/pdfeditor/main/index.html'],
];

// Linux: no printer list, so Print must not wait for one.
for (const [nameSpace, pathname] of editors) {
  const bridge = await patchedBridge('Linux x86_64');
  const frame = editorFrame(bridge, 'Linux x86_64', nameSpace, pathname);
  bridge.sandbox._patchPrintPanel(frame.win);
  await sleep(300);
  const answer = frame.leftMenu.showMenu('file:printpreview');
  check(results, nameSpace + ' on Linux: the print panel still opens',
    frame.shown.join() === 'file:printpreview' && answer === 'shown file:printpreview', frame.shown.join());
  check(results, nameSpace + ' on Linux: every Print button is enabled',
    frame.buttons().every((button) => button.disabled === false));
  frame.buttons().forEach((button) => button.setDisabled(true));
  const panel = frame.view.show();
  check(results, nameSpace + ' on Linux: the panel shown again enables them again',
    panel === frame.view && frame.buttons().every((button) => button.disabled === false));

  const rule = frame.styles.length === 1 ? frame.styles[0].textContent : '';
  const hides = (id) => rule.includes(id);
  check(results, nameSpace + ' on Linux: one style hides the printer, color, copies and sides',
    ['#print-combo-printer', '#print-combo-color-printing', '#print-txt-copies', '#print-combo-sides'].every(hides));
  check(results, nameSpace + ' on Linux: the link to the system dialog goes, Print does the same',
    hides('#print-btn-system-dialog'));
  check(results, nameSpace + ' on Linux: page size, orientation and margins stay',
    !['#print-combo-pages', '#print-combo-orient', '#print-combo-margins'].some(hides));
  if (nameSpace === 'SSE') {
    check(results, 'SSE on Linux: the choice of sheets stays, the page numbers go',
      !hides('#print-combo-range') && hides('#print-spin-pages-from'));
  } else {
    check(results, nameSpace + ' on Linux: the page range goes', hides('#print-combo-range'));
  }

  frame.buttons().forEach((button) => button.setDisabled(true));
  frame.leftMenu.showMenu('file:save');
  check(results, nameSpace + ' on Linux: another panel leaves the buttons alone',
    frame.buttons().every((button) => button.disabled === true));
  bridge.stop();
}

// Linux, File > Print without the printer button of the title bar ever
// used: the File tab opens the menu, and its Print entry shows the panel.
for (const [nameSpace, pathname] of editors) {
  const bridge = await patchedBridge('Linux x86_64');
  const frame = editorFrame(bridge, 'Linux x86_64', nameSpace, pathname);
  bridge.sandbox._patchPrintPanel(frame.win);
  await sleep(300);
  frame.leftMenu.showMenu('file');
  check(results, nameSpace + ' on Linux: opening the File menu leaves the buttons alone',
    frame.buttons().every((button) => button.disabled === true));
  frame.view.show();
  check(results, nameSpace + ' on Linux: the panel opened from File > Print enables every Print button',
    frame.buttons().every((button) => button.disabled === false));
  bridge.stop();
}

// Linux, before web-apps has created the panel: nothing to hook yet, and
// nothing breaks.
{
  const bridge = await patchedBridge('Linux x86_64');
  const frame = editorFrame(bridge, 'Linux x86_64', 'DE', editors[0][1]);
  const print = frame.win.DE.getController('Print');
  const view = print.printSettings;
  print.printSettings = undefined;
  bridge.sandbox._patchPrintPanel(frame.win);
  await sleep(300);
  const answer = frame.leftMenu.showMenu('file');
  print.printSettings = view;
  frame.leftMenu.showMenu('file');
  frame.view.show();
  check(results, 'on Linux a File menu asked for before the panel exists still opens, and the panel is hooked later',
    answer === 'shown file' && frame.buttons().every((button) => button.disabled === false)
    && !bridge.logs.some((line) => line.includes('stays disabled')), bridge.logs.join(' | '));
  bridge.stop();
}

// Windows: the panel keeps its rows and gets the printer list, in the PDF
// editor too.
const printers = [{ Name: 'Office', IsDefault: true, ColorSupported: true }, { Name: 'Label' }];
for (const [nameSpace, pathname] of editors) {
  const bridge = await patchedBridge('Win32', printers);
  const frame = editorFrame(bridge, 'Win32', nameSpace, pathname);
  bridge.sandbox._patchPrintPanel(frame.win);
  await sleep(300);
  frame.leftMenu.showMenu('file:printpreview');
  await sleep(50);
  const [command, param] = frame.win.nativeMessages[0] || [];
  const config = param ? JSON.parse(param) : {};
  check(results, nameSpace + ' on Windows: the panel gets the printer list',
    command === 'printer:config' && (config.printers || []).length === 2 && config.current_printer === 'Office');
  check(results, nameSpace + ' on Windows: no row is hidden', frame.styles.length === 0, String(frame.styles.length));
  check(results, nameSpace + ' on Windows: Print still waits for a printer',
    frame.buttons().every((button) => button.disabled === true));
  bridge.stop();
}

// File > Print shows the view directly. A new show supersedes any old
// request, including a late failure. This is the same view as the icon uses.
for (const [nameSpace, pathname] of editors) {
  const requests = [];
  const bridge = await patchedBridge('Win32', () => new Promise((resolve, reject) => {
    requests.push({ resolve, reject });
  }));
  const frame = editorFrame(bridge, 'Win32', nameSpace, pathname);
  const print = frame.win[nameSpace].getController('Print');
  const state = print._state = { printersList: [], currentPrinter: null };
  const handlers = [];
  const combo = frame.view.cmbPrinter = {
    on(name, fn) { if (name === 'selected') handlers.push(fn); },
    current: null,
    clearSelection() { this.current = null; },
    setRawValue(text) { this.text = text; },
    itemsTemplate(data) { return data.items.map((item) => item.value).join('|'); },
    select(sender, value) {
      this.current = value;
      this.text = value;
      frame.buttons().forEach((button) => button.setDisabled(false));
      handlers.forEach((fn) => fn(sender, { value }));
    },
  };
  frame.win.on_native_message = (command, param) => {
    if (command !== 'printer:config') throw new Error(command);
    const config = JSON.parse(param);
    // The upstream controller appends queues. Its combo preserves the old
    // selection and the programmatic event's sender is the view.
    state.printersList.push(...config.printers);
    state.currentPrinter = config.current_printer || state.currentPrinter;
    if (!combo.current && state.currentPrinter) combo.select(frame.view, state.currentPrinter);
  };
  bridge.sandbox._patchPrintPanel(frame.win);
  await sleep(300);
  frame.leftMenu.showMenu('file');
  frame.view.show();
  const label = nameSpace + ' Windows ';
  check(results, label + 'cold File > Print requests the list once', requests.length === 1);
  if (requests.length !== 1) { bridge.stop(); continue; }
  requests[0].resolve(JSON.stringify([{ Name: 'First' }, { Name: 'Default', IsDefault: true }]));
  await sleep(0);
  check(results, label + 'uses the second queue without recording it as a user choice',
    combo.current === 'Default' && !frame.win._eoChosenPrinter);
  frame.leftMenu.showMenu('file:printpreview');
  frame.view.show();
  check(results, label + 'one request per show and one selection listener',
    requests.length === 3 && handlers.length === 1);
  if (requests.length !== 3) { bridge.stop(); continue; }
  check(results, label + 'old destination cannot be used during refresh',
    combo.current === null && combo.text === '' && frame.buttons().every((button) => button.disabled));
  combo.select(combo, 'First');
  check(results, label + 'manual choice waits for verification',
    combo.current === 'First' && frame.buttons().every((button) => button.disabled));
  requests[2].resolve(JSON.stringify([{ Name: 'First' }, { Name: 'New', IsDefault: true }]));
  await sleep(0);
  requests[1].reject(new Error('Stale reply'));
  await sleep(0);
  check(results, label + 'late result preserves a manual selection and replaces the old snapshot',
    combo.current === 'First' && frame.buttons().every((button) => !button.disabled) &&
    state.printersList.map((p) => p.name).join() === 'First,New');
  frame.view.show();
  requests[3].resolve(JSON.stringify([{ Name: 'New', IsDefault: true }]));
  await sleep(0);
  check(results, label + 'a removed choice never redirects to a different printer',
    combo.current === null && combo.text === '' && state.currentPrinter === null &&
    frame.buttons().every((button) => button.disabled));
  frame.view.show();
  requests[4].reject(new Error('Lookup timed out'));
  await sleep(0);
  check(results, label + 'failure clears the list', state.printersList.length === 0);
  frame.view.show();
  requests[5].resolve('[]');
  await sleep(0);
  check(results, label + 'empty list leaves printing disabled',
    state.printersList.length === 0 && frame.buttons().every((button) => button.disabled));
  frame.view.show();
  requests[6].resolve(JSON.stringify([{ Name: 'First' }]));
  await sleep(0);
  check(results, label + 'retry can restore the exact choice', combo.current === 'First');
  const item = { value: 'A "B" & <C>' };
  check(results, label + 'template escapes the attribute without changing the queue name',
    combo.itemsTemplate({ items: [item] }) === 'A &quot;B&quot; &amp; &lt;C&gt;' && item.value === 'A "B" & <C>');
  bridge.stop();
}

check(results, 'both the frame and the shell route the print shortcut through the bridge',
  source.includes('window._eoPrintShortcut(e, win);') && source.includes('window._eoPrintShortcut(e);'));
for (const platform of ['Win32', 'Linux x86_64', 'MacIntel']) {
  const bridge = await loadBridge({ platform });
  const issued = [];
  const win = { Asc: { editor: {} }, on_native_message: (cmd) => issued.push(cmd) };
  bridge.sandbox.AscDesktopEditor._editorWindow = win;
  bridge.sandbox.AscDesktopEditor.Print = () => issued.push('direct');
  function shortcut(frame, init = {}) {
    const event = {
      key: 'p', ctrlKey: platform !== 'MacIntel', metaKey: platform === 'MacIntel',
      preventDefault() { this.prevented = true; },
      stopPropagation() { this.stopped = true; },
      stopImmediatePropagation() { this.stopped = true; },
      ...init,
    };
    bridge.sandbox._eoPrintShortcut?.(event, frame);
    return event.prevented && event.stopped;
  }
  const first = shortcut(win);
  const second = shortcut(undefined);
  shortcut(win, { shiftKey: true });
  if (platform === 'Win32') shortcut(win, { repeat: true });
  check(results, platform + ' routes each shortcut once and leaves modified shortcuts alone',
    first && second && issued.join() === (platform === 'Win32' ? 'file:print,file:print' : 'direct,direct'),
    issued.join());
  bridge.stopTimers();
}

// macOS: nothing changes.
{
  const bridge = await patchedBridge('MacIntel');
  const frame = editorFrame(bridge, 'MacIntel', 'DE', editors[0][1]);
  bridge.sandbox._patchPrintPanel(frame.win);
  await sleep(300);
  frame.leftMenu.showMenu('file:printpreview');
  await sleep(50);
  check(results, 'on macOS no row is hidden and Print is left as it was',
    frame.styles.length === 0 && frame.buttons().every((button) => button.disabled === true)
    && frame.win.nativeMessages.length === 0);
  bridge.stop();
}

finish(results);
