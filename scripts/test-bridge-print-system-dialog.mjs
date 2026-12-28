// Checks where a print goes once its PDF is written: to the named printer when
// the editor picked one, otherwise to the print dialog of the desktop, and to
// the PDF viewer only when the backend has no such dialog.
//
// Run: node scripts/test-bridge-print-system-dialog.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];

// A bridge with a document open, whose backend answers the dialog command
// with `dialogAnswer` and the viewer command with `viewerAnswer` (a string, or
// a function that throws).
async function printingBridge(dialogAnswer, viewerAnswer = 'ok', platform, printers = []) {
  const sent = [];
  const jobs = [];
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
      print_document: record('print_document', 'ok'),
      list_printers: record('list_printers', typeof printers === 'function' ? printers : JSON.stringify(printers)),
      print_to_printer: record('print_to_printer', (args) => {
        jobs.push(args);
        sent.push(args.printer);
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
  return { bridge, calls, errors, editorWindow, sent, jobs, dialogs };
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
  for (const mode of [{ usesystemdialog: false }, { quickPrint: true }]) {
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

{
  const test = await printingBridge('printed', 'ok', 'Win32', second);
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  test.editorWindow.Asc.editor.__eoReviewViewNotLeft = true;
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'First' } }));
  check(results, 'a failed review exit blocks serialization and dispatch',
    test.calls.length === 0 && test.errors.length === 1 && !desktop._isPrinting, test.calls.join());
  test.bridge.stopTimers();
}

for (const printer of [null, '']) {
  const test = await printingBridge('unavailable', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  await desktop.Print(JSON.stringify({ nativeOptions: { printer, usesystemdialog: false } }));
  check(results, 'a Windows panel with no destination stops before conversion (' + JSON.stringify(printer) + ')',
    !test.calls.length && test.errors.length === 1 && !desktop._isPrinting, test.calls.join());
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
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', usesystemdialog: false, ...options } }));
  const writes = docType === 'pdf' ? '' : 'write_editor_bin,';
  const job = test.jobs[0];
  check(results, 'direct print copy count: ' + label,
    test.calls.join() === writes + 'print_document,print_to_printer' &&
    test.jobs.length === 1 && job.printer === 'Office' && job.copies === count &&
    ('copies' in job) === (count !== undefined) && !test.errors.length && !desktop._isPrinting,
    JSON.stringify([test.calls, test.jobs, test.errors]));
  test.bridge.stopTimers();
}

for (const copies of [0, -1, 1.5, 1000, 32767, '2', null, true, [2], {}]) {
  const test = await printingBridge('printed', 'ok', 'Win32');
  const desktop = test.bridge.sandbox.AscDesktopEditor;
  await desktop.Print(JSON.stringify({ nativeOptions: { printer: 'Office', copies } }));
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

finish(results);
