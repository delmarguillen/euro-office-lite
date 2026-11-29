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
async function printingBridge(dialogAnswer, viewerAnswer = 'ok') {
  const calls = [];
  const record = (command, answer) => (args) => {
    calls.push(command);
    return typeof answer === 'function' ? answer(args) : answer;
  };
  const bridge = await loadBridge({
    invoke: {
      write_editor_bin: record('write_editor_bin', 'ok'),
      print_document: record('print_document', 'ok'),
      print_to_printer: record('print_to_printer', 'ok'),
      print_with_system_dialog: record('print_with_system_dialog', dialogAnswer),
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
  return { bridge, calls, errors, editorWindow };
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

finish(results);
