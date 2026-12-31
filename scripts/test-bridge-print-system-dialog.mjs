// Checks where a print goes once its PDF is written: to the named printer when
// the editor picked one, otherwise to the print dialog of the desktop, and to
// the PDF viewer only when the backend has no such dialog.
//
// Run: node scripts/test-bridge-print-system-dialog.mjs [path/to/bridge.js]
import { check, finish, loadBridge, loadSdkjsSnippet } from './bridge-test-harness.mjs';

const results = [];

// A bridge with a document open, whose backend answers the dialog command
// with `dialogAnswer` and the viewer command with `viewerAnswer` (a string, or
// a function that throws).
async function printingBridge(dialogAnswer, viewerAnswer = 'ok', platform, printers = [], printError) {
  const sent = [];
  const jobs = [];
  const pdfs = [];
  const dialogs = [];
  const calls = [];
  const record = (command, answer) => (args) => {
    calls.push(command);
    return typeof answer === 'function' ? answer(args) : answer;
  };
  const bridge = await loadBridge({
    platform,
    invoke: {
      write_editor_bin: record('write_editor_bin', 'ok'),
      print_document: record('print_document', (args) => { pdfs.push(args); return 'ok'; }),
      list_printers: record('list_printers', typeof printers === 'function' ? printers : JSON.stringify(printers)),
      print_to_printer: record('print_to_printer', (args) => {
        jobs.push(args);
        sent.push(args.printer);
        if (printError) throw printError;
        return 'ok';
      }),
      print_with_system_dialog: record('print_with_system_dialog', (args) => {
        dialogs.push(args);
        return typeof dialogAnswer === 'function' ? dialogAnswer(args) : dialogAnswer;
      }),
      open_pdf_viewer: record('open_pdf_viewer', viewerAnswer),
    },
  });
  const errors = [];
  bridge.sandbox.__TAURI__.dialog = {
    message: (text) => { errors.push(text); return Promise.resolve(); },
  };
  const editorWindow = {
    endSaveCalls: [],
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave(code) { this.endSaveCalls.push(code); },
  };
  bridge.sandbox.AscDesktopEditor._editorWindow = editorWindow;
  return { bridge, calls, errors, editorWindow, sent, jobs, dialogs, pdfs };
}

// cell/api.js stores advancedOptions in the window and sends only the
// nativeOptions through Print. Page indices are zero-based or null.
function pickSheets(test, type, tabs, start, end, ignore = false) {
  test.editorWindow.Asc.editor.asc_getActiveWorksheetIndex = () => 0;
  test.editorWindow.Asc.editor.asc_getActiveWorksheetId = () => 'sheet-1';
  test.editorWindow.AscDesktopEditor_PrintOptions = {
    advancedOptions: {
      asc_getPrintType: () => type,
      asc_getActiveSheetsArray: () => tabs,
      asc_getIgnorePrintArea: () => ignore,
      asc_getStartPageIndex: () => start,
      asc_getEndPageIndex: () => end,
    },
  };
}

// Hold the request at the save that already owns Editor.bin.
async function printAfterWrite(test, nativeOptions, duringWrite) {
  let release;
  const shell = test.bridge.sandbox;
  shell._eoLastWrite = { done: new Promise(resolve => { release = resolve; }) };
  const pending = shell.AscDesktopEditor.Print(JSON.stringify({ nativeOptions }));
  duringWrite();
  release();
  await pending;
  shell._eoLastWrite = null;
}

function afterThePdf(calls) {
  return calls.slice(calls.indexOf('print_document') + 1).join(',');
}

async function printed(dialogAnswer, optionsJson, viewerAnswer) {
  const run = await printingBridge(dialogAnswer, viewerAnswer);
  await run.bridge.sandbox.AscDesktopEditor.Print(optionsJson);
  run.bridge.stopTimers();
  return run;
}

let run = await printed('printed');
check(results, 'a print without a printer asks the system dialog',
  afterThePdf(run.calls) === 'print_with_system_dialog', afterThePdf(run.calls));
check(results, 'a printed document ends the print without an error',
  run.editorWindow.endSaveCalls.join() === '0' && run.errors.length === 0);

run = await printed('cancelled');
check(results, 'a cancelled dialog does not open the viewer',
  afterThePdf(run.calls) === 'print_with_system_dialog', afterThePdf(run.calls));
check(results, 'a cancelled dialog is not an error',
  run.editorWindow.endSaveCalls.join() === '0' && run.errors.length === 0);

run = await printed('unavailable');
check(results, 'without a system dialog the PDF viewer opens',
  afterThePdf(run.calls) === 'print_with_system_dialog,open_pdf_viewer', afterThePdf(run.calls));

// A backend older than the command answers nothing.
run = await printed(null);
check(results, 'an answer that is not a word of the dialog opens the viewer',
  afterThePdf(run.calls) === 'print_with_system_dialog,open_pdf_viewer', afterThePdf(run.calls));

// The viewer is the fallback: when it cannot be opened either, that shows.
run = await printed('unavailable', undefined, () => { throw new Error('the desktop could not open the PDF'); });
check(results, 'a viewer that cannot be opened shows the error',
  run.errors.length === 1 && run.editorWindow.endSaveCalls.join() === '1',
  run.errors.length + ' error(s), end save ' + run.editorWindow.endSaveCalls.join());

run = await printed(() => { throw new Error('the desktop could not print the document'); });
check(results, 'a failed print shows the error and opens no viewer',
  afterThePdf(run.calls) === 'print_with_system_dialog' && run.errors.length === 1,
  afterThePdf(run.calls));
check(results, 'a failed print ends with an error code',
  run.editorWindow.endSaveCalls.join() === '1');
check(results, 'a failed print leaves the bridge ready for the next one',
  run.bridge.sandbox.AscDesktopEditor._isPrinting === false);

run = await printed('printed', JSON.stringify({ nativeOptions: { printer: 'Office' } }));
check(results, 'a printer picked in the editor is printed to directly',
  afterThePdf(run.calls) === 'print_to_printer', afterThePdf(run.calls));

// The system link supplies both a printer and a request to show the dialog.
// A printer already selected in the panel must never bypass confirmation.
for (const outcome of ['printed', 'cancelled', 'unavailable', 'error']) {
  const answer = outcome === 'error' ? () => { throw new Error('dialog failed'); } : outcome;
  const test = await printingBridge(answer, 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  const failed = outcome === 'error' || outcome === 'unavailable';
  for (const printer of ['Office', null]) {
    test.calls.length = 0;
    test.errors.length = 0;
    await desktop.Print(JSON.stringify({ nativeOptions: { printer, usesystemdialog: true } }));
    const label = 'Windows system dialog (' + printer + ', ' + outcome + ')';
    check(results, label + ' never falls back to direct print or a viewer',
      afterThePdf(test.calls) === 'print_with_system_dialog', test.calls.join(','));
    check(results, label + ' releases printing and reports only failures',
      desktop._isPrinting === false && test.errors.length === Number(failed) &&
      test.editorWindow.endSaveCalls.at(-1) === Number(failed));
  }
  for (const mode of [{ usesystemdialog: false, pages: 'all' }, { quickPrint: true }]) {
    test.calls.length = 0;
    await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', ...mode } }));
    check(results, 'Windows named printer still works after ' + outcome + ' ' + JSON.stringify(mode),
      afterThePdf(test.calls) === 'print_to_printer', test.calls.join(','));
  }
  test.bridge.stopTimers();
}

const quick = JSON.stringify({ nativeOptions: { quickPrint: true } });
const second = [{ Name: 'First' }, { Name: 'Second', IsDefault: true }];
for (const [label, rows, chosen, expected] of [
  ['default is second', second, null, 'Second'],
  ['explicit selection wins', second, 'First', 'First'],
  ['removed explicit selection', second, 'Removed', null],
  ['no queues', [], null, null],
  ['no default', [{ Name: 'Only' }], null, null],
  ['lookup failed', () => { throw new Error('Offline'); }, null, null],
]) {
  const test = await printingBridge('unavailable', 'ok', 'Win32', rows);
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  test.editorWindow._eoChosenPrinter = chosen;
  await desktop.Print(quick);
  const expectedCalls = expected
    ? 'list_printers,write_editor_bin,print_document,print_to_printer'
    : 'list_printers';
  check(results, 'Windows quick print with no name: ' + label,
    test.calls.join() === expectedCalls && test.sent.join() === (expected || '') &&
    test.errors.length === Number(!expected) && !desktop._isPrinting, test.calls.join());
  test.bridge.stopTimers();
}

for (const [chosen, expected] of [['First', 'First'], ['Removed', null], [null, 'Second']]) {
  const test = await printingBridge('unavailable', 'ok', 'Win32', second);
  test.editorWindow._eoChosenPrinter = chosen;
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Second', quickPrint: true } }));
  check(results, 'named quick print respects the session choice: ' + chosen,
    test.sent.join() === (expected || '') && test.errors.length === Number(!expected) &&
    (!chosen || test.calls[0] === 'list_printers') && (expected || test.calls.length === 1) &&
    !desktop._isPrinting, test.calls.join());
  test.bridge.stopTimers();
}

for (const [chosen, later, expected] of [
  [null, 'First', 'Second'],
  ['First', 'Second', 'First'],
  ['Removed', 'Second', null],
]) {
  let release;
  const test = await printingBridge('unavailable', 'ok', 'Win32', () => new Promise((resolve) => {
    release = resolve;
  }));
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  test.editorWindow._eoChosenPrinter = chosen;
  const pending = desktop.Print(quick);
  test.editorWindow._eoChosenPrinter = later;
  release?.(JSON.stringify(second));
  await pending;
  check(results, 'changing the panel does not redirect a pending job from ' + (chosen || 'default'),
    test.sent.join() === (expected || '') && test.errors.length === Number(!expected) &&
    test.editorWindow._eoChosenPrinter === later && !desktop._isPrinting, test.sent.join());
  test.bridge.stopTimers();
}

// Exercise the SDK's exit up to the first operation after undo. The bridge
// must refuse to print that intermediate state on every desktop platform.
for (const platform of ['Win32', 'MacIntel', 'Linux x86_64']) {
  for (const view of ['Final', 'Original']) {
    const test = await printingBridge('printed', 'ok', platform, second);
    const { bridge, editorWindow } = test;
    const desktop = bridge.sandbox.AscDesktopEditor;
    desktop._currentDocType = 'word';
    bridge.sandbox.Asc = editorWindow.Asc;
    const modes = editorWindow.Asc.c_oAscDisplayModeInReview = { Edit: 0, Final: 1, Original: 2, Simple: 3 };
    bridge.run('function CDocument() {}');
    for (const method of ['IsViewModeInReview', 'EndViewModeInReview', 'SetDisplayModeInReview']) {
      await loadSdkjsSnippet(bridge, 'src/sdkjs/word/Editor/Document.js',
        'CDocument.prototype.' + method + ' = function(', '\n};');
    }
    const doc = bridge.run('new CDocument()');
    const api = editorWindow.Asc.editor;
    api.WordControl = { m_oLogicDocument: doc };
    let serializations = 0;
    api.asc_nativeGetFile = () => { serializations++; return 'bin'; };
    doc.ViewModeInReview = { mode: modes[view] };
    doc.sendEvent = () => {};
    doc.CollaborativeEditing = { Set_GlobalLock() {} };
    doc.History = { Index: 1, Clear_Redo() { throw new Error('Failed after undo'); } };
    doc.Document_Undo = () => { doc.History.Index--; };
    desktop.onDocumentModifiedChanged(true);
    const label = platform + ' after failed ' + view + ' exit';
    check(results, label + ': the bridge detects a partial undo',
      !bridge.run('_eoLeaveReviewView(Asc.editor)') && doc.History.Index === 0 &&
      api.__eoReviewViewNotLeft && bridge.logs.some(line => line.includes('Failed after undo')));
    if (platform === 'Win32') {
      await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'First', pages: 'all', usesystemdialog: false } }));
    } else {
      await desktop.Print();
    }
    check(results, label + ': no serialization, conversion or dispatch',
      serializations === 0 && test.calls.length === 0 && doc.History.Index === 0, test.calls.join());
    check(results, label + ': one error, printing released, edits protected',
      test.errors.length === 1 && editorWindow.endSaveCalls.join() === '1' && !desktop._isPrinting &&
      bridge.run('!_eoPrintRunning && !_eoSavesPending && _eoHasUnsavedChanges()'));
    bridge.stopTimers();
  }
}

for (const printer of [null, '']) {
  const test = await printingBridge('unavailable', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  await desktop.Print(JSON.stringify({ nativeOptions: { printer, usesystemdialog: false } }));
  check(results, 'a Windows panel with no destination stops before conversion (' + JSON.stringify(printer) + ')',
    !test.calls.length && test.errors.length === 1 && !desktop._isPrinting, test.calls.join());
  test.bridge.stopTimers();
}

for (const nativeOptions of [{}, { pages: '2' }, { pages: 'all', copies: 2 }]) {
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._pendingPrinter = 'Previous';
  await desktop.Print(JSON.stringify({ nativeOptions }));
  check(results, 'incomplete Windows panel does not reuse a destination: ' + JSON.stringify(nativeOptions),
    !test.calls.length && test.errors.length === 1 && !desktop._isPrinting);
  test.bridge.stopTimers();
}

// The direct Windows panel is the only route that forwards its copy count.
// Every valid request still creates exactly one PDF and one print job.
for (const [label, options, count, docType, platform] of [
  ['two copies', { copies: 2 }, 2, 'word', 'Win32'],
  ['explicit one', { copies: 1 }, 1, 'cell', 'Win32'],
  ['upper bound', { copies: 999 }, 999, 'slide', 'Win32'],
  ['PDF copies', { copies: 2 }, 2, 'pdf', 'Win32'],
  ['absent count', {}, undefined, 'word', 'Win32'],
  ['quick ignores panel count', { copies: 2, quickPrint: true }, undefined, 'word', 'Win32'],
  ['Linux unchanged', { copies: 2 }, undefined, 'word', 'Linux x86_64'],
  ['macOS unchanged', { copies: 2 }, undefined, 'word', 'MacIntel'],
]) {
  const test = await printingBridge('printed', 'ok', platform);
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = docType;
  test.editorWindow.Asc.editor.getDocumentRenderer = () => ({ Save: () => new Uint8Array([1, 2]) });
  if (docType === 'cell') pickSheets(test, 0, [0], null, null);
  else options.pages = 'all';
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', usesystemdialog: false, ...options } }));
  const writes = docType === 'pdf' ? '' : 'write_editor_bin,';
  const job = test.jobs[0];
  check(results, 'direct print copy count: ' + label,
    test.calls.join() === writes + 'print_document,print_to_printer' &&
    test.jobs.length === 1 && job.printer === 'Office' && job.copies === count &&
    ('copies' in job) === (count !== undefined) && !('pages' in job) &&
    !test.errors.length && !desktop._isPrinting,
    JSON.stringify([test.calls, test.jobs, test.errors]));
  test.bridge.stopTimers();
}

for (const copies of [0, -1, 1.5, 1000, 32767, '2', null, true, [2], {}]) {
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', pages: 'all', copies } }));
  check(results, 'reject invalid direct copies before serialization: ' + JSON.stringify(copies),
    !test.calls.length && test.errors.length === 1 && /1\b.*999/.test(test.errors[0]) &&
    test.editorWindow.endSaveCalls.join() === '1' && !desktop._isPrinting,
    JSON.stringify([test.calls, test.errors]));
  test.bridge.stopTimers();
}

{
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', usesystemdialog: true, copies: 1000 } }));
  check(results, 'the Windows dialog owns its copy count',
    afterThePdf(test.calls) === 'print_with_system_dialog' && !test.jobs.length && !test.errors.length &&
    test.dialogs.length === 1 && test.dialogs[0].requested === true && !('copies' in test.dialogs[0]));
  test.bridge.stopTimers();
}

for (const [type, pages] of [['word', '2-4,6'], ['slide', '-2,4-'], ['pdf', '2']]) {
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = type;
  test.editorWindow.Asc.editor.getDocumentRenderer = () => ({ Save: () => new Uint8Array([1, 2]) });
  const nativeOptions = { printer: 'Office', usesystemdialog: false, pages, copies: 2 };
  await desktop.Print(JSON.stringify({ nativeOptions }));
  check(results, type + ' sends a single range request with the copy count',
    test.jobs.length === 1 && test.jobs[0].pages === pages && test.jobs[0].copies === 2 &&
    test.pdfs.length === 1 && !('pages' in test.pdfs[0]) && !test.errors.length);
  test.bridge.stopTimers();
}

for (const pages of [undefined, '', ' ', null, 2, ['2'], {}]) {
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = 'word';
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', usesystemdialog: false, pages } }));
  check(results, 'missing or malformed page selection: ' + JSON.stringify(pages),
    !test.calls.length && test.errors.length === 1 && !desktop._isPrinting);
  test.bridge.stopTimers();
}

for (const [type, start, end, pages] of [
  [0, 0, 0, '1-1'],
  [0, null, 2, '-3'],
  [1, 1, null, '2-'],
  [1, 1, 3, '2-4'],
  [1, null, null, undefined],
]) {
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = 'cell';
  pickSheets(test, type, type === 0 ? [0] : null, start, end, type === 1);
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', usesystemdialog: false } }));
  check(results, 'spreadsheet page indices ' + JSON.stringify([start, end]),
    test.jobs.length === 1 && test.jobs[0].pages === pages && !test.errors.length &&
    test.pdfs.length === 1 && !!test.pdfs[0].allSheets === (type === 1) &&
    !!test.pdfs[0].ignorePrintArea === (type === 1), JSON.stringify(test.jobs));
  test.bridge.stopTimers();
}

for (const usesystemdialog of [false, true]) {
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = 'cell';
  const panel = JSON.stringify({ nativeOptions: { printer: 'Office', usesystemdialog } });
  const unsupported = test.bridge.run("_t('printSelectionError')");
  for (const choice of [
    null, [2, [0]], [0, [0, 1]], [0, [1]], [0, null], [0, []], [3, [0]], [1, null, -1], [1, null, 0.5],
    [0, [0], 1, true],
  ]) {
    test.errors.length = 0;
    if (choice) pickSheets(test, choice[0], choice[1], choice[2] ?? null, null, choice[3]);
    await desktop.Print(panel);
    check(results, 'reject unsupported sheet choice ' + JSON.stringify({ usesystemdialog, choice }),
      !test.calls.length && test.errors.length === 1 && !desktop._isPrinting &&
      test.errors[0] === unsupported && !test.editorWindow.AscDesktopEditor_PrintOptions, test.calls.join());
  }
  test.errors.length = 0;
  desktop._currentDocType = 'word';
  const nativeOptions = { printer: 'Office', usesystemdialog, pages: 'all' };
  await desktop.Print(JSON.stringify({ nativeOptions, printOptions: { selection: 1 } }));
  check(results, 'reject a Word selection before printing, system dialog: ' + usesystemdialog,
    !test.calls.length && test.errors.length === 1 && test.errors[0] === unsupported && !desktop._isPrinting);
  test.bridge.stopTimers();
}

for (const [error, expected] of [
  ['invalid-print-page-range', 'printSelectionError'],
  ['the print program ended with exit code: 1', 'printErrorMsg'],
]) {
  const test = await printingBridge('printed', 'ok', 'Win32', [], error);
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = 'word';
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', pages: '2' } }));
  check(results, 'distinguish rejected pages from an uncertain print result: ' + error,
    test.jobs.length === 1 && test.errors.length === 1 && !desktop._isPrinting &&
    test.errors[0] === test.bridge.run("_t('" + expected + "')"));
  test.bridge.stopTimers();
}

{
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = 'cell';
  pickSheets(test, 0, [0], 1, 1);
  const settings = test.editorWindow.AscDesktopEditor_PrintOptions.advancedOptions;
  await printAfterWrite(test, { printer: 'Office', usesystemdialog: false }, () => {
    settings.asc_getPrintType = () => 1;
    settings.asc_getStartPageIndex = settings.asc_getEndPageIndex = () => null;
  });
  check(results, 'a pending print keeps its sheet and page despite changes during a save',
    test.jobs.length === 1 && test.jobs[0].pages === '2-2' &&
    test.pdfs.length === 1 && !test.pdfs[0].allSheets && !test.errors.length);
  pickSheets(test, 0, [0], 1, 1);
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', usesystemdialog: true } }));
  check(results, 'the Windows dialog chooses its own range within a single active sheet',
    test.dialogs.length === 1 && test.dialogs[0].requested && !('pages' in test.dialogs[0]) &&
    test.pdfs.length === 2 && !test.pdfs[1].allSheets && !('pages' in test.pdfs[1]));
  test.bridge.stopTimers();
}

for (const usesystemdialog of [false, true]) {
  for (const change of ['switch', 'replace', 'missing id']) {
    const test = await printingBridge('printed', 'ok', 'Win32');
    const desktop = test.bridge.sandbox.AscDesktopEditor;
    desktop._currentDocType = 'cell';
    pickSheets(test, 0, [0], null, null);
    const editor = test.editorWindow.Asc.editor;
    if (change === 'missing id') editor.asc_getActiveWorksheetId = () => undefined;
    await printAfterWrite(test, { printer: 'Office', usesystemdialog }, () => {
      if (change === 'switch') editor.asc_getActiveWorksheetIndex = () => 1;
      if (change === 'replace') editor.asc_getActiveWorksheetId = () => 'sheet-2';
    });
    check(results, 'refuse changed sheet ' + JSON.stringify({ usesystemdialog, change }),
      !test.calls.length && test.errors.length === 1 && !desktop._isPrinting &&
      test.errors[0] === test.bridge.run("_t('printSelectionError')"));
    test.bridge.stopTimers();
  }
}

for (const type of ['word', 'slide', 'pdf', 'cell']) {
  for (const change of ['save', 'edit', 'replace']) {
    const test = await printingBridge('printed', 'ok', 'Win32');
    const desktop = test.bridge.sandbox.AscDesktopEditor;
    desktop._currentDocType = type;
    const history = { Index: 0, Points: [{ Items: [{}] }], UserSavedIndex: -1 };
    test.editorWindow.AscCommon = { History: history };
    test.editorWindow.Asc.editor.getDocumentRenderer = () => ({ Save: () => new Uint8Array([1, 2]) });
    const nativeOptions = { printer: 'Office', usesystemdialog: false };
    if (type === 'cell') pickSheets(test, 1, null, 1, 1);
    else nativeOptions.pages = '2';
    await printAfterWrite(test, nativeOptions, () => {
      history.UserSavedIndex = 0;
      if (change === 'edit') history.Points[0].Items.push({});
      if (change === 'replace') history.Points[0] = { Items: [{}] };
    });
    const expected = change === 'save'
      ? test.jobs.length === 1 && test.jobs[0].pages === (type === 'cell' ? '2-2' : '2') && !test.errors.length
      : !test.calls.length && test.errors.length === 1 && test.errors[0] === test.bridge.run("_t('printSelectionError')");
    check(results, type + ' range after a pending write: ' + change, expected && !desktop._isPrinting, test.calls.join());
    test.bridge.stopTimers();
  }
}

for (const [platform, options] of [
  ['Win32', { usesystemdialog: true }],
  ['Win32', { quickPrint: true }],
  ['Linux x86_64', { usesystemdialog: false }],
  ['MacIntel', { usesystemdialog: false }],
]) {
  const test = await printingBridge('printed', 'ok', platform);
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  desktop._currentDocType = 'word';
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', pages: '2', ...options } }));
  const requests = options.usesystemdialog ? test.dialogs : test.jobs;
  check(results, platform + ' leaves panel ranges out of ' + JSON.stringify(options),
    requests.length === 1 && !('pages' in requests[0]) && !test.errors.length);
  test.bridge.stopTimers();
}

finish(results);
