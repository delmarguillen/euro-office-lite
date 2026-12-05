// Checks that "All sheets", picked in the print panel or in the PDF export of
// the spreadsheet editor, reaches the backend: without it the PDF holds the
// active sheet only. The active sheets and the selection are sent as nothing,
// as before. A print that did not come from the panel (Ctrl+P, the quick
// print) asks for all sheets, each within its print area.
//
// Run: node scripts/test-bridge-sheet-pdf-all-sheets.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];
const PDF = 513;
const XLSX = 257;
// c_oAscPrintType in sdkjs.
const ACTIVE_SHEETS = 0;
const ENTIRE_WORKBOOK = 1;
const SELECTION = 2;

async function editorBridge(docType, dialogAnswer) {
  const sent = { save_file_as: [], print_document: [] };
  const bridge = await loadBridge({
    invoke: {
      write_editor_bin: () => 'ok',
      current_document: () => ({ token: 'open-token', name: 'book.xlsx' }),
      pick_save_target: () => ({ token: 'save-token', name: dialogAnswer }),
      save_file_as: (args) => { sent.save_file_as.push(args); return 'ok'; },
      print_document: (args) => { sent.print_document.push(args); return null; },
      print_with_system_dialog: () => 'printed',
      recovery_mark_saved: () => null,
      set_window_title: () => null,
      set_document_modified: () => null,
    },
  });
  bridge.sandbox.__TAURI__.dialog = { message: () => Promise.resolve() };
  bridge.sandbox.AscDesktopEditor._currentDocType = docType;
  const editorWindow = {
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave() {},
  };
  bridge.sandbox.AscDesktopEditor._editorWindow = editorWindow;
  return { bridge, sent, editorWindow };
}

// What the print panel of the spreadsheet editor hands over (asc_CAdjustPrint).
function panelChoice(printType, ignorePrintArea) {
  return {
    advancedOptions: {
      asc_getPrintType: () => printType,
      asc_getIgnorePrintArea: () => ignorePrintArea,
      asc_getNativeOptions: () => ({}),
    },
  };
}

// What the quick print hands over: sdkjs turns it into all sheets with the
// print areas ignored (_printDesktop in cell/api.js).
function quickPrintChoice() {
  return {
    advancedOptions: {
      asc_getPrintType: () => ENTIRE_WORKBOOK,
      asc_getIgnorePrintArea: () => true,
      asc_getNativeOptions: () => ({ quickPrint: true }),
    },
  };
}

// The JSON sdkjs builds for an export from what the export dialog picked.
function exportJson(printType, ignorePrintArea = false) {
  return JSON.stringify({
    spreadsheetLayout: { ignorePrintArea, sheetsProps: {}, formulaProps: {} },
    documentLayout: {},
    adjustOptions: { printType },
  });
}

// One print from the panel (sdkjs leaves the choice in the editor window and
// calls Print), then one with Ctrl+P, which calls Print alone.
async function printedArgs(docType, choice) {
  const run = await editorBridge(docType, null);
  run.editorWindow.AscDesktopEditor_PrintOptions = choice;
  await run.bridge.run(`AscDesktopEditor.Print('{}')`);
  await run.bridge.run(`AscDesktopEditor.Print()`);
  run.bridge.stopTimers();
  return run.sent.print_document;
}

async function exportedArgs(docType, jsonOptions, dialogAnswer = 'book.pdf', fileType = PDF) {
  const run = await editorBridge(docType, dialogAnswer);
  run.bridge.sandbox.__json = jsonOptions;
  await run.bridge.run(`AscDesktopEditor.LocalFileSave('saveas=true', '', null, ${fileType}, __json)`);
  run.bridge.stopTimers();
  return run.sent.save_file_as[0];
}

const show = (args) => JSON.stringify(args);
const asksForAll = (args) => !!args && args.allSheets === true;
const asksForNothing = (args) => !!args && !('allSheets' in args) && !('ignorePrintArea' in args);
const asksForAllWithPrintAreas = (args) => asksForAll(args) && !('ignorePrintArea' in args);

let prints = await printedArgs('cell', panelChoice(ENTIRE_WORKBOOK, false));
check(results, 'a print of all sheets asks the backend for all sheets',
  asksForAll(prints[0]) && !('ignorePrintArea' in prints[0]), show(prints[0]));
check(results, 'a Ctrl+P after it asks for all sheets within their print areas',
  asksForAllWithPrintAreas(prints[1]), show(prints[1]));

prints = await printedArgs('cell', panelChoice(ENTIRE_WORKBOOK, true));
check(results, 'a print of all sheets that ignores print areas says so',
  asksForAll(prints[0]) && prints[0].ignorePrintArea === true, show(prints[0]));
check(results, 'a Ctrl+P after it does not reuse the print areas the panel ignored',
  asksForAllWithPrintAreas(prints[1]), show(prints[1]));

for (const [name, printType] of [['the active sheets', ACTIVE_SHEETS], ['the selection', SELECTION]]) {
  prints = await printedArgs('cell', panelChoice(printType, true));
  check(results, `a print of ${name} asks for nothing, as before`, asksForNothing(prints[0]), show(prints[0]));
  check(results, `a Ctrl+P after a print of ${name} asks for all sheets`,
    asksForAllWithPrintAreas(prints[1]), show(prints[1]));
}

prints = await printedArgs('cell', undefined);
check(results, 'a Ctrl+P asks for all sheets within their print areas',
  asksForAllWithPrintAreas(prints[0]), show(prints[0]));

prints = await printedArgs('cell', quickPrintChoice());
check(results, 'a quick print asks for all sheets within their print areas, as Ctrl+P',
  asksForAllWithPrintAreas(prints[0]), show(prints[0]));

let args = await exportedArgs('cell', exportJson(ENTIRE_WORKBOOK));
check(results, 'a PDF export of all sheets asks the backend for all sheets',
  asksForAll(args) && !('ignorePrintArea' in args) && args.token === 'save-token', show(args));

args = await exportedArgs('cell', exportJson(ENTIRE_WORKBOOK, true));
check(results, 'a PDF export of all sheets that ignores print areas says so',
  asksForAll(args) && args.ignorePrintArea === true, show(args));

for (const [name, printType] of [['the active sheets', ACTIVE_SHEETS], ['the selection', SELECTION]]) {
  args = await exportedArgs('cell', exportJson(printType));
  check(results, `a PDF export of ${name} asks for nothing, as before`, asksForNothing(args), show(args));
}

for (const jsonOptions of ['', '{}', 'not json', '{"adjustOptions":{}}', 'null']) {
  args = await exportedArgs('cell', jsonOptions);
  check(results, `a PDF export with the options ${show(jsonOptions)} asks for nothing`,
    asksForNothing(args), show(args));
}

args = await exportedArgs('cell', exportJson(ENTIRE_WORKBOOK), 'book.xlsx', XLSX);
check(results, 'a Save As to XLSX asks for nothing', asksForNothing(args), show(args));

// Only a spreadsheet has sheets: the same options from another editor are
// not passed on.
for (const docType of ['word', 'slide']) {
  prints = await printedArgs(docType, panelChoice(ENTIRE_WORKBOOK, false));
  check(results, `a ${docType} print asks for nothing`, asksForNothing(prints[0]), show(prints[0]));
  check(results, `a ${docType} Ctrl+P asks for nothing`, asksForNothing(prints[1]), show(prints[1]));
  args = await exportedArgs(docType, exportJson(ENTIRE_WORKBOOK));
  check(results, `a ${docType} PDF export asks for nothing`, asksForNothing(args), show(args));
}

finish(results);
