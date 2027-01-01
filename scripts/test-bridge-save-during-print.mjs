// Ctrl+S while a print runs. A save must not replace the print's input.
// Windows direct and quick printing release that input before the driver
// answers. Close and the next print must still wait for the output PDF.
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

// The dialog or printer lookup waits for `dialog`. Each of the other
// phases can be held separately to exercise both orders of completion.
async function printing({ modified, windowsQuick = false, windowsPanel, sheet = false, pdf = false, held = {} }) {
  const backend = { modified: false, savesPending: 0, starts: 0, releases: [], reports: [], invalidId: false };
  const ids = new Set();
  let nextId = 0;
  const commands = [];
  const errors = [];
  const dialog = deferred();
  backend.inputs = [];
  const record = (command, answer) => (args) => {
    commands.push(command);
    if (command === 'write_editor_bin') backend.inputs.push(args.data);
    if (command === 'print_document' && args.pdfChanges !== undefined) backend.inputs.push(args.pdfChanges);
    return answer;
  };
  const bridge = await loadBridge({
    platform: windowsQuick || windowsPanel ? 'Win32' : 'Linux x86_64',
    invoke: {
      set_document_modified: ({ modified }) => {
        backend.modified = modified;
        backend.reports.push(modified);
      },
      set_save_pending: async ({ pending, id }) => {
        if (pending) {
          backend.starts++;
          id = backend.starts === 1 && held.registration ? await held.registration.promise : ++nextId;
          if (Number.isSafeInteger(id) && id > 0) ids.add(id);
        } else {
          backend.releases.push(id);
          if (!ids.delete(id)) backend.invalidId = true;
        }
        backend.savesPending = ids.size;
        return pending ? id : null;
      },
      write_editor_bin: record('write_editor_bin', held.input?.promise ?? 'ok'),
      print_document: record('print_document', held.convert?.promise ?? 'ok'),
      list_printers: record('list_printers', dialog.promise),
      print_to_printer: record('print_to_printer', held.driver?.promise ?? 'ok'),
      print_with_system_dialog: record('print_with_system_dialog', dialog.promise),
      current_document: () => ({ token: 'tok-current', name: 'report.docx' }),
      force_close: record('force_close', 'ok'),
      save_file: record('save_file', held.write?.promise ?? 'ok'),
      save_pdf: record('save_pdf', held.write?.promise ?? 'ok'),
      pick_save_target: record('pick_save_target', held.target ?? null),
      save_file_as: ({ copy }) => {
        commands.push(copy ? 'export' : 'save_file_as');
        return copy ? 'copy' : 'ok';
      },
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
  if (pdf) {
    editor._currentDocType = 'pdf';
    editorWindow.Asc.editor.getDocumentRenderer = () => ({ Save: () => new Uint8Array([1]) });
  }
  if (sheet) await attachSheet(bridge, editorWindow, modified);
  if (modified) editor.onDocumentModifiedChanged(true);
  const nativeOptions = windowsQuick ? { quickPrint: true } : {
    printer: 'Office', pages: 'all', usesystemdialog: windowsPanel === 'dialog',
  };
  const startPrint = () => editor.Print(windowsQuick || windowsPanel ? JSON.stringify({ nativeOptions }) : undefined);
  if (!held.manual) startPrint();
  await settleAll();
  const backendUnsaved = () => backend.modified || backend.savesPending > 0;
  const pageUnsaved = () => !!bridge.run('_eoHasUnsavedChanges()');
  return { bridge, editor, editorWindow, backend, commands, errors, dialog, backendUnsaved, pageUnsaved, startPrint };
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
  check(results, 'Windows save waits for discovery without writing the print input',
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
  for (const action of ['cancel', 'cancel after undo settles', 'commit', 'unwritten', 'detached']) {
    const run = await printing({ modified: true, windowsQuick: true, sheet: true });
    const { editorWindow, bridge, backend } = run;
    const label = (failed ? 'print error' : 'print success') + ', undo, type, ' + action;
    editorWindow.undo();
    if (action === 'cancel after undo settles') await settleAll();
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
    const dirty = !action.startsWith('cancel');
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

const queues = JSON.stringify([{ Name: 'Office', IsDefault: true }]);
function deliveryOnly(run) {
  return run.editor._isPrinting && run.backend.savesPending === 1 &&
    run.bridge.run('_eoSavesPending === 1 && !_eoWrites.size && _eoHasUnsavedChanges()');
}

function released(run) {
  return !run.editor._isPrinting && !run.backend.savesPending && !run.backend.invalidId &&
    run.bridge.run('!_eoPrintRunning && !_eoWrites.size && !_eoSavesPending');
}

// The editor can reuse the same byte buffer and make edits without a new
// History point. Only the bytes at the click may reach the printer.
for (const type of ['word', 'cell', 'slide', 'pdf']) {
  for (const mode of ['reported', 'unreported', 'unreported during save']) {
    const label = type + ' quick print, edit ' + mode;
    const notify = mode === 'reported';
    const saving = mode === 'unreported during save';
    const held = { manual: true, write: saving ? deferred() : null };
    const run = await printing({ modified: !notify, windowsQuick: true, pdf: type === 'pdf', held });
    run.editor._currentDocType = type;
    if (saving) {
      await pressSave(run);
      run.backend.inputs.length = 0;
    }
    const bytes = new Uint8Array([65]);
    let reads = 0;
    const capture = () => { reads++; return bytes; };
    const api = run.editorWindow.Asc.editor;
    api.asc_nativeGetFile = capture;
    api.getDocumentRenderer = () => ({ Save: capture });
    const job = run.startPrint();
    const expected = saving ? (type === 'pdf' ? 'save_pdf' : 'write_editor_bin,save_file') : 'list_printers';
    check(results, label + ': captured in memory before waiting',
      reads === 1 && run.commands.join() === expected, run.commands.join());
    bytes[0] = 66;
    if (notify) run.editor.onDocumentModifiedChanged(true);
    if (saving) held.write.resolve('ok');
    run.dialog.resolve(queues);
    await job;
    await settleAll();
    check(results, label + ': sent A exactly once and retained B',
      reads === 1 && run.backend.inputs.join() === 'QQ==' && bytes[0] === 66 &&
      run.commands.filter(cmd => cmd === 'print_to_printer').length === 1 &&
      released(run) && !run.errors.length, run.commands.join());
    if (!saving) checkStillUnsaved(run, label);
    run.bridge.stopTimers();
  }
}

for (const before of [true, false]) {
  const run = await printing({ modified: true, windowsQuick: true, held: { manual: true } });
  const api = run.editorWindow.Asc.editor;
  let reads = 0;
  api.asc_nativeGetFile = () => { reads++; return 'bin'; };
  api.__eoReviewViewNotLeft = before;
  const job = run.startPrint();
  api.__eoReviewViewNotLeft = true;
  run.dialog.resolve(queues);
  await job;
  await settleAll();
  check(results, 'failed review exit ' + (before ? 'before' : 'during') + ' discovery prevents output',
    reads === Number(!before) && run.commands.join() === (before ? '' : 'list_printers') &&
    released(run) && run.errors.length === 1, run.commands.join());
  run.bridge.stopTimers();
}

// A reported revision change invalidates the snapshot. Capture errors
// also wait for the earlier save before allowing EndSave or an alert.
for (const fail of [false, true]) {
  const held = { manual: true, write: deferred() };
  const run = await printing({ modified: true, windowsQuick: true, held });
  await pressSave(run);
  let reads = 0;
  run.editorWindow.Asc.editor.asc_nativeGetFile = () => { reads++; return fail ? null : 'bin'; };
  const job = run.startPrint();
  await settleAll();
  check(results, 'quick print waits for the earlier write even after a capture failure',
    reads === 1 && !run.editorWindow.endSaveCalls.length && !run.errors.length && run.editor._isPrinting);
  if (!fail) run.editor.onDocumentModifiedChanged(true);
  held.write.resolve('ok');
  run.dialog.resolve(queues);
  await job;
  await settleAll();
  check(results, 'quick print refuses ' + (fail ? 'failed capture' : 'changed revision') + ' after a save',
    reads === 1 && run.commands.join() === 'write_editor_bin,save_file' &&
    released(run) && run.errors.length === 1, run.commands.join());
  if (!fail) checkStillUnsaved(run, 'quick print refused after a save');
  run.bridge.stopTimers();
}

// A printer must not see the job before native Close protects its PDF.
// A waiting save has a separate ID (1) even if registration fails.
for (const modified of [false, true]) {
  for (const id of ['reject', undefined, null, 0, -1, '1', 1.5, 2 ** 53, 101]) {
    const held = { registration: deferred(), write: deferred(), driver: deferred() };
    const run = await printing({ modified, windowsQuick: modified, windowsPanel: 'direct', held });
    const label = (modified ? 'dirty quick' : 'clean direct') + ', registration ' + String(id);
    run.dialog.resolve(queues);
    await settleAll();
    await pressSave(run);
    check(results, label + ': registration holds both delivery and the next write',
      run.commands.at(-1) === 'print_document' && run.backend.savesPending === 1 &&
      run.bridge.run('_eoSavesPending === 2') && !run.editorWindow.endSaveCalls.length, run.commands.join());
    if (id === 'reject') held.registration.reject(Error('Could not register print'));
    else held.registration.resolve(id);
    await settleAll();
    const accepted = id === 101;
    const attempts = () => run.commands.filter(name => name === 'print_to_printer').length;
    check(results, label + ': only a valid ID allows printing, the write stays protected',
      attempts() === Number(accepted) && run.commands.at(-1) === 'save_file' &&
      run.editor._isPrinting === accepted && !run.editorWindow.endSaveCalls.length &&
      run.bridge.run('_eoSavesPending') === 1 + Number(accepted) &&
      run.backend.savesPending === 1 + Number(accepted) && !run.backend.invalidId, run.commands.join());
    held.write.resolve('ok');
    held.driver.resolve('ok');
    await settleAll();
    check(results, label + ': no retries, leaked IDs or duplicate EndSave',
      attempts() === Number(accepted) && run.backend.starts === 2 && run.errors.length === Number(!accepted) &&
      run.editorWindow.endSaveCalls.join() === '0' && released(run) && !run.pageUnsaved() && !run.backendUnsaved());
    run.bridge.stopTimers();
  }
}

{
  const held = { registration: deferred() };
  const run = await printing({ modified: true, windowsPanel: 'direct', held });
  held.registration.reject(Error('Could not register print'));
  await settleAll();
  check(results, 'a rejected registration alone leaves the original edit protected',
    !run.commands.includes('print_to_printer') && run.errors.length === 1 && run.backend.starts === 1 &&
    run.editorWindow.endSaveCalls.join() === '1' && released(run) && run.backendUnsaved() && run.pageUnsaved());
  run.bridge.stopTimers();
}

// Advance just the five-second registration timer without waiting in real time.
function registrationClock({ sandbox }) {
  const { setTimeout, clearTimeout } = sandbox;
  const clock = { starts: 0, clears: 0 };
  sandbox.setTimeout = (fn, ms) => {
    if (ms !== 5000) return setTimeout(fn, ms);
    clock.starts++;
    clock.fire = fn;
    return clock;
  };
  sandbox.clearTimeout = id => {
    if (id !== clock) return clearTimeout(id);
    clock.clears++;
    clock.fire = null;
  };
  return clock;
}

for (const quick of [false, true]) {
  for (const arrival of ['on time', 'late before save ends', 'late after save ends', 'never']) {
    const held = { manual: true, convert: deferred(), registration: deferred(), write: deferred(), driver: deferred() };
    const run = await printing({ modified: quick, windowsQuick: quick, windowsPanel: 'direct', held });
    const { backend, bridge, commands } = run;
    const clock = registrationClock(bridge);
    const label = (quick ? 'quick' : 'direct') + ' registration ' + arrival;
    let ended = false;
    run.startPrint().then(() => { ended = true; });
    run.dialog.resolve(queues);
    await settleAll();
    check(results, label + ': no deadline for conversion',
      !clock.starts && commands.at(-1) === 'print_document');
    held.convert.resolve('ok');
    await settleAll();
    await pressSave(run);
    check(results, label + ': only the registration is timed',
      clock.starts === 1 && clock.fire && !ended && !commands.includes('save_file') && backend.savesPending === 1);
    const timely = arrival === 'on time';
    if (timely) held.registration.resolve(101);
    else clock.fire?.();
    await settleAll();
    check(results, label + ': the save proceeds independently and the deadline is cleared',
      clock.clears === 1 && !clock.fire && ended === !timely && run.editor._isPrinting === timely &&
      run.errors.length === Number(!timely) && commands.at(-1) === 'save_file' && !backend.releases.length &&
      backend.savesPending === 1 + Number(timely) && bridge.run('_eoSavesPending') === 1 + Number(timely));
    const earlyRelease = arrival === 'late before save ends';
    if (earlyRelease) held.registration.resolve(101);
    await settleAll();
    check(results, label + ': a late ID never releases the pending save',
      backend.releases.join() === (earlyRelease ? '101' : '') && backend.savesPending === 1 + Number(timely) &&
      !run.editorWindow.endSaveCalls.length && run.pageUnsaved());
    held.write.resolve('ok');
    await settleAll();
    if (arrival === 'late after save ends') held.registration.resolve(101);
    held.driver.resolve('ok');
    await settleAll();
    const expected = earlyRelease ? '101,1' : arrival === 'never' ? '1' : '1,101';
    check(results, label + ': each known ID released once, no late delivery or second EndSave',
      ended && released(run) && !run.pageUnsaved() && !run.backendUnsaved() &&
      backend.starts === 2 && backend.releases.join() === expected && run.errors.length === Number(!timely) &&
      commands.filter(name => name === 'print_to_printer').length === Number(timely) &&
      run.editorWindow.endSaveCalls.join() === '0' && clock.starts === 1 && clock.clears === 1, commands.join());
    bridge.stopTimers();
  }
}

// The save can start on either side of the release. None of the earlier
// phases may let it overwrite the input being converted.
for (const failConversion of [false, true]) {
  const held = { input: deferred(), convert: deferred(), driver: deferred() };
  const run = await printing({ modified: true, windowsQuick: true, held });
  const trace = () => run.commands.join();
  await pressSave(run);
  check(results, 'save held during queue lookup', trace() === 'list_printers' && run.backend.savesPending === 2);
  run.dialog.resolve(queues);
  await settleAll();
  check(results, 'save held during print serialization', trace() === 'list_printers,write_editor_bin', trace());
  held.input.resolve('ok');
  await settleAll();
  check(results, 'save held during conversion', trace() === 'list_printers,write_editor_bin,print_document', trace());
  if (failConversion) held.convert.reject(Error('Conversion failed'));
  else held.convert.resolve('ok');
  await settleAll();
  check(results, 'conversion releases the queued save, failure=' + failConversion,
    trace().endsWith('write_editor_bin,save_file') && run.editorWindow.endSaveCalls.join() === '0' &&
    (failConversion ? released(run) && !run.commands.includes('print_to_printer') : deliveryOnly(run)), trace());
  held.driver.resolve('ok');
  await settleAll();
  check(results, 'no second completion after conversion, failure=' + failConversion,
    released(run) && !run.backendUnsaved() && !run.pageUnsaved() &&
    run.errors.length === Number(failConversion) && run.editorWindow.endSaveCalls.join() === '0');
  run.bridge.stopTimers();
}

for (const action of ['save', 'save as', 'export', 'cancel', 'failed save', 'pdf']) {
  for (const failed of [false, true]) {
    const held = { driver: deferred() };
    if (action === 'save as' || action === 'export') held.target = { name: 'new.docx', token: 'target' };
    if (action === 'failed save') held.write = deferred();
    const run = await printing({ modified: true, windowsPanel: 'direct', held, pdf: action === 'pdf' });
    const label = action + ' during ' + (failed ? 'failed delivery' : 'successful delivery');
    const dirty = ['cancel', 'failed save', 'export'].includes(action);
    if (action === 'export') {
      run.editor.onDocumentModifiedChanged(false);
      run.bridge.sandbox._eoRequestExport(() => {
        run.editor.LocalFileSave('saveas=true', '', null, DOCX, '');
      });
    } else {
      await pressSave(run, ['save as', 'cancel'].includes(action) ? 'saveas=true' : '');
    }
    held.write?.resolve('not acknowledged');
    await settleAll();
    const expected = { 'save as': 'save_file_as', export: 'export', cancel: 'pick_save_target', pdf: 'save_pdf' };
    check(results, label + ': save resolves before the printer',
      run.commands.at(-1) === (expected[action] || 'save_file') && deliveryOnly(run) &&
      run.backend.modified === dirty && run.editorWindow.endSaveCalls.join() === String(Number(dirty)),
      run.commands.join());
    if (failed) held.driver.reject(Error('Driver failed'));
    else held.driver.resolve('ok');
    await settleAll();
    check(results, label + ': late completion cannot alter the save result or retry',
      released(run) && run.backendUnsaved() === dirty && run.pageUnsaved() === dirty &&
      run.commands.filter(name => name === 'print_to_printer').length === 1 &&
      run.errors.length === Number(failed) + Number(action === 'failed save') &&
      run.editorWindow.endSaveCalls.join() === String(Number(dirty)), run.commands.join());
    run.bridge.stopTimers();
  }
}

{
  const held = { manual: true, write: deferred(), driver: deferred() };
  const run = await printing({ modified: true, windowsPanel: 'direct', held });
  await pressSave(run);
  run.startPrint();
  await pressSave(run);
  check(results, 'a print and the next save wait for an earlier write',
    run.commands.join() === 'write_editor_bin,save_file' && run.backend.savesPending === 3);
  held.write.resolve('ok');
  await settleAll();
  check(results, 'earlier write, print, later write keep their order',
    run.commands.join() === 'write_editor_bin,save_file,write_editor_bin,print_document,print_to_printer,write_editor_bin,save_file' &&
    deliveryOnly(run), run.commands.join());
  held.driver.resolve('ok');
  await settleAll();
  check(results, 'the two writes have their own completions', released(run) &&
    run.editorWindow.endSaveCalls.join() === '0,0' && !run.backendUnsaved());
  run.bridge.stopTimers();
}

{
  const run = await printing({ modified: true, windowsPanel: 'dialog' });
  await pressSave(run);
  check(results, 'the native Windows dialog still holds the save',
    run.commands.join() === 'write_editor_bin,print_document,print_with_system_dialog');
  run.dialog.resolve('cancelled');
  await settleAll();
  check(results, 'the Windows dialog releases the save on dismissal',
    run.commands.at(-1) === 'save_file' && released(run) && !run.backendUnsaved());
  run.bridge.stopTimers();
}

for (const failed of [false, true]) {
  const held = { driver: deferred(), write: deferred() };
  const run = await printing({ modified: true, windowsQuick: true, held });
  run.dialog.resolve(queues);
  await settleAll();
  await pressSave(run);
  check(results, 'a later write starts during quick delivery',
    run.commands.at(-1) === 'save_file' && run.backend.savesPending === 2);
  if (failed) held.driver.reject(Error('Driver failed'));
  else held.driver.resolve('ok');
  await settleAll();
  check(results, 'driver completion leaves the write protected, failure=' + failed,
    !run.editor._isPrinting && !run.editorWindow.endSaveCalls.length &&
    run.backend.savesPending === 1 && run.pageUnsaved());
  held.write.resolve('ok');
  await settleAll();
  check(results, 'the write alone ends the save after the driver, failure=' + failed,
    run.editorWindow.endSaveCalls.join() === '0' && !run.backendUnsaved() && !run.pageUnsaved() && released(run));
  run.bridge.stopTimers();
}

{
  const held = { driver: deferred() };
  const run = await printing({ modified: false, windowsPanel: 'direct', held });
  run.startPrint();
  const closing = run.bridge.run('_eoRequestClose(true)');
  await settleAll();
  check(results, 'even a clean delivery protects the PDF from Close and another print',
    deliveryOnly(run) && !run.backend.modified && !run.commands.includes('force_close') &&
    run.commands.filter(name => name === 'print_document').length === 1 && run.errors.length === 1);
  held.driver.resolve('ok');
  await closing;
  await settleAll();
  check(results, 'a clean document closes once after the printer answers',
    released(run) && run.editorWindow.endSaveCalls.join() === '0' &&
    run.commands.join() === 'write_editor_bin,print_document,print_to_printer,force_close', run.commands.join());
  run.bridge.stopTimers();
}

finish(results);
