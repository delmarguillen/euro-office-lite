// Ctrl+S while a print runs, which on Linux is for as long as the print
// dialog is open. A print and a save hand the document to the backend in the
// same file, so the save waits: it is made when the print ends, however it
// ends, and until then the document still counts as unsaved.
//
// The fake backend keeps what the Rust side keeps (AppState.modified and
// AppState.saves_pending) and reads them as app_quit::has_unsaved_changes
// does. sdkjs calls onDocumentModifiedChanged(false) as a save begins.
//
// Run: node scripts/test-bridge-save-during-print.mjs [path/to/bridge.js]
import { check, finish, loadBridge, loadSdkjsSnippet } from './bridge-test-harness.mjs';

const results = [];
const DOCX = 65;

// A backend command the check answers when it chooses.
function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}

async function settleAll() {
  for (let i = 0; i < 10; i++) await new Promise((resolve) => setImmediate(resolve));
}

// A bridge with report.docx open and a print whose dialog is open: `dialog`
// closes it, with the answer of the backend or with its error.
async function printing({ modified, windowsQuick = false, sheet = false }) {
  const backend = { modified: false, savesPending: 0, reports: [] };
  const commands = [];
  const errors = [];
  const dialog = deferred();
  const record = (command, answer) => () => { commands.push(command); return answer; };
  const bridge = await loadBridge({
    platform: windowsQuick ? 'Win32' : 'Linux x86_64',
    invoke: {
      set_document_modified: ({ modified }) => {
        backend.modified = modified;
        backend.reports.push(modified);
      },
      set_save_pending: ({ pending }) => { backend.savesPending += pending ? 1 : -1; },
      write_editor_bin: record('write_editor_bin', 'ok'),
      print_document: record('print_document', 'ok'),
      list_printers: record('list_printers', dialog.promise),
      print_to_printer: record('print_to_printer', 'ok'),
      print_with_system_dialog: record('print_with_system_dialog', dialog.promise),
      current_document: () => ({ token: 'tok-current', name: 'report.docx' }),
      force_close: record('force_close', 'ok'),
      save_file: record('save_file', 'ok'),
      pick_save_target: record('pick_save_target', null),
    },
  });
  bridge.sandbox.__TAURI__.dialog = {
    message: (text) => { errors.push(text); return Promise.resolve(); },
  };
  const editorWindow = {
    endSaveCalls: [],
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave(code) { this.endSaveCalls.push(code); },
  };
  const editor = bridge.sandbox.AscDesktopEditor;
  editor._editorWindow = editorWindow;
  editor._currentDocType = sheet ? 'cell' : 'word';
  if (sheet) await attachSheet(bridge, editorWindow, modified);
  if (modified) editor.onDocumentModifiedChanged(true);
  editor.Print(windowsQuick ? JSON.stringify({ nativeOptions: { quickPrint: true } }) : undefined);
  await settleAll();
  const backendUnsaved = () => backend.modified || backend.savesPending > 0;
  const pageUnsaved = () => !!bridge.run('_eoHasUnsavedChanges()');
  return { bridge, editor, editorWindow, backend, commands, errors, dialog, backendUnsaved, pageUnsaved };
}

// What sdkjs does on Ctrl+S: it reports the document as saved, then asks the
// bridge to write it.
async function pressSave(run, param = '') {
  run.editor.onDocumentModifiedChanged(false);
  run.bridge.run(`AscDesktopEditor.LocalFileSave('${param}', '', null, ${DOCX}, '')`);
  await settleAll();
}

function checkStillUnsaved(run, when) {
  check(results, when + ': the page counts the document as unsaved', run.pageUnsaved());
  check(results, when + ': the backend counts the document as unsaved', run.backendUnsaved(),
    JSON.stringify(run.backend));
}

function checkSaved(run, when) {
  check(results, when + ': the document is written', run.commands.includes('save_file'), run.commands.join(' '));
  check(results, when + ': the page counts nothing as unsaved', !run.pageUnsaved());
  check(results, when + ': the backend counts nothing as unsaved', !run.backendUnsaved(),
    JSON.stringify(run.backend));
}

// Ctrl+S with the print dialog open, and the dialog then prints.
{
  const run = await printing({ modified: true });
  check(results, 'the print dialog is open', run.commands.at(-1) === 'print_with_system_dialog', run.commands.join(' '));
  await pressSave(run);
  check(results, 'dialog open: the save has not written over what the print reads',
    run.commands.filter((name) => name === 'write_editor_bin').length === 1 && !run.commands.includes('save_file'),
    run.commands.join(' '));
  checkStillUnsaved(run, 'dialog open');
  run.dialog.resolve('printed');
  await settleAll();
  checkSaved(run, 'dialog closed');
  check(results, 'dialog closed: sdkjs is told once, by the save, that it ended well',
    run.editorWindow.endSaveCalls.join() === '0', 'end save ' + run.editorWindow.endSaveCalls.join());
  run.bridge.stopTimers();
}

// The portal goes away with the dialog open: the print fails, the save is
// made all the same.
{
  const run = await printing({ modified: true });
  await pressSave(run);
  run.dialog.reject(new Error('the desktop portal went away before it answered'));
  await settleAll();
  check(results, 'print failed: the error is shown', run.errors.length === 1, run.errors.length + ' dialogs');
  checkSaved(run, 'print failed');
  check(results, 'print failed: the bridge is ready for the next print',
    run.editor._isPrinting === false);
  run.bridge.stopTimers();
}

// The document was saved when the print began, and is edited and saved with
// the dialog open: the edit must not end up in no file and counted as saved.
{
  const run = await printing({ modified: false });
  run.editor.onDocumentModifiedChanged(true);
  await pressSave(run);
  checkStillUnsaved(run, 'edited with the dialog open');
  run.dialog.resolve('cancelled');
  await settleAll();
  checkSaved(run, 'edited with the dialog open, dialog cancelled');
  run.bridge.stopTimers();
}

// Save As waits the same way and then opens its dialog.
{
  const run = await printing({ modified: true });
  await pressSave(run, 'saveas=true');
  check(results, 'Save As with the dialog open: nothing is asked yet',
    !run.commands.includes('pick_save_target'), run.commands.join(' '));
  run.dialog.resolve('printed');
  await settleAll();
  check(results, 'Save As once the print has ended: the file dialog opens',
    run.commands.includes('pick_save_target'), run.commands.join(' '));
  run.bridge.stopTimers();
}

// A print with no save waiting ends as before.
{
  const run = await printing({ modified: true });
  run.dialog.resolve('printed');
  await settleAll();
  check(results, 'a print alone: sdkjs is told that it ended',
    run.editorWindow.endSaveCalls.join() === '0', 'end save ' + run.editorWindow.endSaveCalls.join());
  checkStillUnsaved(run, 'a print alone');
  run.bridge.stopTimers();
}

// A Windows queue timeout must finish a waiting save without ever sending a job.
for (const saveAs of [false, true]) {
  const run = await printing({ modified: true, windowsQuick: true });
  await pressSave(run, saveAs ? 'saveas=true;' : '');
  check(results, 'Windows save waits for discovery without serializing the print',
    run.commands.join() === 'list_printers', run.commands.join());
  if (run.commands.includes('list_printers')) run.dialog.reject(new Error('Printer lookup timed out'));
  else run.dialog.resolve('cancelled');
  await settleAll();
  check(results, 'Windows timeout releases ' + (saveAs ? 'Save As' : 'Save'),
    run.commands.includes(saveAs ? 'pick_save_target' : 'save_file') &&
    !run.commands.includes('print_document') && !run.editor._isPrinting &&
    run.backend.savesPending === 0 && run.errors.length === 1, run.commands.join());
  run.bridge.stopTimers();
}

// Closing with unsaved edits while quick print is waiting for Windows.
{
  const run = await printing({ modified: true, windowsQuick: true });
  // EndSave repeats the SDK's dirty flag without making another edit.
  run.editorWindow.DesktopOfflineAppDocumentEndSave = (code) => {
    if (code === 1) run.editor.onDocumentModifiedChanged(true);
  };
  run.editorWindow.Asc.editor.asc_Save = () => { pressSave(run); };
  run.bridge.sandbox.__TAURI__.dialog.message = async (text, options) => {
    if (options?.buttons?.yes) return options.buttons.yes;
    run.errors.push(text);
  };
  const closing = run.bridge.run('_eoRequestClose(true)');
  await settleAll();
  check(results, 'close waits for printer discovery with edits protected',
    run.commands.join() === 'list_printers' && run.backendUnsaved(), run.commands.join());
  if (run.commands.includes('list_printers')) run.dialog.reject(new Error('Printer lookup timed out'));
  else run.dialog.resolve('cancelled');
  await closing;
  await settleAll();
  check(results, 'close saves exactly once before closing after a Windows lookup failure',
    run.commands.join() === 'list_printers,write_editor_bin,save_file,force_close' &&
    !run.editor._isPrinting && !run.backendUnsaved() && run.errors.length === 1, run.commands.join());
  run.bridge.stopTimers();
}

// A real edit after the close request must still cancel it.
{
  const run = await printing({ modified: true, windowsQuick: true });
  const closing = run.bridge.run('_eoRequestClose(true)');
  await settleAll();
  run.editor.onDocumentModifiedChanged(true);
  if (run.commands.includes('list_printers')) run.dialog.reject(new Error('Printer lookup timed out'));
  else run.dialog.resolve('cancelled');
  await closing;
  await settleAll();
  check(results, 'a later edit keeps the document open after the timeout',
    !run.commands.includes('force_close') && run.backendUnsaved() &&
    !run.editor._isPrinting && run.errors.length === 1, run.commands.join());
  run.bridge.stopTimers();
}

// A clean document may be edited while Windows is still choosing a queue.
// A clean notification from print completion cannot certify those edits.
for (const failed of [false, true]) {
  const run = await printing({ modified: false, windowsQuick: true });
  const label = failed ? 'lookup failed' : 'print finished';
  let outcome;
  run.editorWindow.DesktopOfflineAppDocumentEndSave = (code) => {
    outcome = code;
    run.editor.onDocumentModifiedChanged(false);
  };
  run.editor.onDocumentModifiedChanged(true);
  let prompts = 0;
  run.bridge.sandbox.__TAURI__.dialog.message = async (_text, options) => {
    if (options?.buttons?.yes) {
      prompts++;
      return options.buttons.cancel;
    }
  };
  const closing = run.bridge.run('_eoRequestClose(true)');
  await settleAll();
  if (failed) run.dialog.reject(new Error('Timeout'));
  else if (run.commands.includes('list_printers')) {
    run.dialog.resolve(JSON.stringify([{ Name: 'Office', IsDefault: true }]));
  } else run.dialog.resolve('cancelled');
  await closing;
  await settleAll();
  check(results, label + ': the edit during printing still requires confirmation',
    outcome === Number(failed) && prompts === 1 && !run.commands.includes('force_close') && run.pageUnsaved() &&
    run.backendUnsaved() && !run.editor._isPrinting, run.commands.join());
  run.bridge.stopTimers();
}

// Use the spreadsheet SDK's user-save check, with one edit that can be
// undone while Windows is resolving the printer. Cell input has its own
// editStart/editEnd notifications before it reaches the workbook history.
async function attachSheet(bridge, frame, modified) {
  bridge.run('var AscCommon = { CHistory: function() {} };');
  await loadSdkjsSnippet(bridge, 'src/sdkjs/cell/Local/api.js',
    'AscCommon.CHistory.prototype.Have_Changes = function(IsNotUserSave, IsNoSavedNoModifyed)', '\n\t};');
  frame.AscCommon = bridge.sandbox.AscCommon;
  const history = frame.AscCommon.History = new frame.AscCommon.CHistory();
  Object.assign(history, {
    Index: modified ? 0 : -1, UserSavedIndex: null, ForceSave: false,
    Points: modified ? [{ Items: [{}] }] : [],
    Is_UserSaveMode: () => true,
  });
  const states = frame.Asc.c_oAscCellEditorState = { editStart: 1, editEnd: 0 };
  const api = frame.Asc.editor;
  const desktop = bridge.sandbox.AscDesktopEditor;
  const report = () => desktop.onDocumentModifiedChanged(history.Have_Changes(undefined, true));
  let notify;
  api.asc_registerCallback = (name, cb) => { if (name === 'asc_onEditCell') notify = cb; };
  api.asc_closeCellEditor = (cancel) => {
    if (!cancel) {
      history.Points[0] = { Items: [{}] };
      history.Index = 0;
    }
    notify(states.editEnd);
    report();
    return true;
  };
  frame.undo = () => {
    history.Index = -1;
    report();
  };
  frame.startTyping = () => notify(states.editStart);
  frame.DesktopOfflineAppDocumentEndSave = (code) => {
    frame.endSaveCalls.push(code);
    if (code) history.UserSavedIndex = api.LastUserSavedIndex;
    report();
  };
  desktop.CreateEditorApi(api);
}

for (const failed of [false, true]) {
  for (const action of ['cancel', 'commit', 'unwritten', 'detached']) {
    const run = await printing({ modified: true, windowsQuick: true, sheet: true });
    const { editorWindow, bridge, backend } = run;
    const label = (failed ? 'print error' : 'print success') + ', undo, type, ' + action;
    editorWindow.undo();
    editorWindow.startTyping();
    await settleAll();
    if (action === 'unwritten') bridge.run('_eoUnwritten = _eoRevision()');
    if (action === 'detached') bridge.run('_eoDetachedHistories.add(AscCommon.History)');
    const firstReport = backend.reports.length;
    check(results, label + ': cell protects both sides before print ends',
      backend.modified && run.pageUnsaved() && bridge.run('_eoEditingCell'));
    if (failed) run.dialog.reject(new Error('Printer lookup timed out'));
    else run.dialog.resolve(JSON.stringify([{ Name: 'Office', IsDefault: true }]));
    await settleAll();
    check(results, label + ': no clean signal while the cell is open',
      !run.editor._isPrinting && !backend.savesPending && backend.modified && run.pageUnsaved() &&
      bridge.run('_eoEditingCell && _eoUnsavedChanges') && backend.reports.slice(firstReport).every(Boolean) &&
      editorWindow.endSaveCalls.join() === String(Number(failed)) && run.errors.length === Number(failed));
    let prompts = 0;
    bridge.sandbox.__TAURI__.dialog.message = async (_, options) => {
      if (options?.buttons?.yes) prompts++;
      return options?.buttons?.cancel;
    };
    await bridge.run('_eoRequestClose(true)');
    check(results, label + ': cancelling Close preserves the active edit',
      prompts === 1 && !run.commands.includes('force_close') && backend.modified && bridge.run('_eoEditingCell'));
    editorWindow.Asc.editor.asc_closeCellEditor(action !== 'commit');
    await settleAll();
    const dirty = action !== 'cancel';
    check(results, label + ': only a cancelled edit on a clean history clears the notice',
      !bridge.run('_eoEditingCell') && run.pageUnsaved() === dirty && run.backendUnsaved() === dirty &&
      bridge.run('_eoUnsavedChanges') === dirty && (dirty || !bridge.run('_eoUnwritten')));
    run.bridge.stopTimers();
  }
}

// Start clean, commit A while the queue lookup waits, then start B. A
// clean notification at B's cancellation must not discard A. A real undo
// of A must still let the user close without a second prompt.
for (const failed of [false, true]) {
  const run = await printing({ modified: false, windowsQuick: true, sheet: true });
  const { editorWindow, bridge, backend, editor } = run;
  const api = editorWindow.Asc.editor;
  const label = (failed ? 'print error' : 'print success') + ' with A committed and B open';
  check(results, label + ': initially clean during queue lookup',
    run.commands.join() === 'list_printers' && !run.pageUnsaved() && !run.backendUnsaved());
  editorWindow.startTyping();
  api.asc_closeCellEditor(false);
  await settleAll();
  editorWindow.startTyping();
  const firstReport = backend.reports.length;
  if (failed) run.dialog.reject(new Error('Printer lookup timed out'));
  else run.dialog.resolve(JSON.stringify([{ Name: 'Office', IsDefault: true }]));
  await settleAll();
  check(results, label + ': B stays open and protected',
    !editor._isPrinting && editorWindow.endSaveCalls.join() === String(Number(failed)) &&
    run.errors.length === Number(failed) && bridge.run('_eoEditingCell') && backend.modified);
  api.asc_closeCellEditor(true);
  editor.onDocumentModifiedChanged(false);
  await settleAll();
  let prompts = 0;
  bridge.sandbox.__TAURI__.dialog.message = async (_, options) => {
    if (options?.buttons?.yes) prompts++;
    return options?.buttons?.cancel;
  };
  await bridge.run('_eoRequestClose(true)');
  check(results, label + ': cancelling B leaves A unsaved and Close asks',
    !bridge.run('_eoEditingCell') && run.pageUnsaved() && backend.modified &&
    backend.reports.slice(firstReport).every(Boolean) && prompts === 1 && !run.commands.includes('force_close'));
  editorWindow.undo();
  await settleAll();
  await bridge.run('_eoRequestClose(true)');
  check(results, label + ': undoing A permits a clean close',
    !run.pageUnsaved() && !run.backendUnsaved() && prompts === 1 &&
    run.commands.filter(name => name === 'force_close').length === 1);
  bridge.stopTimers();
}

finish(results);
