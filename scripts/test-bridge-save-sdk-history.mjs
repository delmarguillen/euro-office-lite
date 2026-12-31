// Run: node scripts/test-bridge-save-sdk-history.mjs [path/to/bridge.js]
// Run the SDK's history, dirty check, Save and EndSave. Only the history
// points, the UI and the offline coauthoring callbacks are stood in for.
import { check, finish, loadBridge, loadSdkjsSnippet } from './bridge-test-harness.mjs';

const results = [];
const tick = () => new Promise(resolve => setImmediate(resolve));
const local = 'src/sdkjs/word/Local/api.js';

async function setup(platform, invoke = {}) {
  const r = { disk: 'original', picks: [], exits: 0, modified: false };
  const bridge = await loadBridge({ platform, invoke: {
    list_printers: () => new Promise((resolve, reject) => { r.queues = { resolve, reject }; }),
    print_document: () => 'ok',
    print_to_printer: () => { r.printed = true; return r.delivery || 'ok'; },
    current_document: () => ({ name: 'old.docx' }),
    set_document_modified: ({ modified }) => { r.modified = modified; },
    write_editor_bin: ({ data }) => { r.bin = Buffer.from(data, 'base64').toString(); return 'ok'; },
    pick_save_target: () => new Promise(resolve => r.picks.push(resolve)),
    save_file_as: ({ copy }) => { if (!copy) r.disk = r.bin; return copy ? 'copy' : 'ok'; },
    force_close: () => { r.exits++; },
    ...invoke,
  } });
  bridge.sandbox.__TAURI__.dialog = { message: async (_, { buttons }) => buttons?.cancel };
  await loadSdkjsSnippet(bridge, 'src/sdkjs/word/Editor/History.js',
    'function RecalcData() {', 'this.PosInCurPoint = null;\n}');
  bridge.run(`
    var AscCommon = { CHistory: CHistory, CMemory: function() { this.Init = function() {}; } };
    var Asc = { asc_docs_api: function() {}, c_oAscAsyncActionType: {}, c_oAscAsyncAction: {} };
    CHistory.prototype.Is_UserSaveMode = function() { return this.UserSaveMode; };
    var history = AscCommon.History = new CHistory();
    history.UserSaveMode = true;
    var editor = Asc.editor = new Asc.asc_docs_api();
    AscDesktopEditor._currentDocType = 'word';
    AscDesktopEditor._editorWindow = window;
    editor.asc_isDocumentCanSave = editor._saveLocalCheck = function() { return true; };
    editor.isPdfEditor = function() { return false; };
    editor.CoAuthoringApi = { askSaveChanges: function(callback) { callback(); } };
    editor._onSaveCallback = function() {
      history.Reset_SavedIndex(true);
      editor.UpdateInterfaceState();
    };
    editor.UpdateInterfaceState = function() {
      AscDesktopEditor.onDocumentModifiedChanged(history.Have_Changes(undefined, true));
    };
    editor.asc_nativeGetFile = function() { return history.Points[history.Index].bytes; };
    editor.sync_EndAction = editor.sendEvent = function() {};
    function DesktopOfflineUpdateLocalName() {}
    function DesktopOfflineAppDocumentStartSave() {
      editor.write = AscDesktopEditor.LocalFileSave('saveas=true', '', null, 65, '');
    }
  `);
  for (const start of ['AscCommon.CHistory.prototype.Reset_SavedIndex = function(IsUserSave)',
    'AscCommon.CHistory.prototype.Have_Changes = function(IsNotUserSave, IsNoSavedNoModifyed)',
    "Asc['asc_docs_api'].prototype.asc_Save = function (isNoUserSave, isSaveAs, isResaveAttack, options)",
    'window["DesktopOfflineAppDocumentEndSave"] = function(error, hash, password)']) {
    await loadSdkjsSnippet(bridge, local, start, '\n};');
  }
  const { history, editor } = bridge.sandbox;
  r.edit = bytes => {
    history.Points.splice(++history.Index, Infinity, { Items: [{}], bytes });
    editor.UpdateInterfaceState();
  };
  r.undo = () => { history.Index--; editor.UpdateInterfaceState(); };
  r.save = () => { editor.canSave = true; editor.asc_Save(false, true); return editor.write; };
  r.edit('original');
  history.Reset_SavedIndex(true);
  editor.UpdateInterfaceState();
  await tick();
  return Object.assign(r, { history, editor, bridge, stop: bridge.stopTimers });
}

const target = { name: 'saved.docx', token: 'saved' };

// Cancelling the first Save As during a print must preserve an edit, but
// cannot resurrect one already undone during lookup or driver delivery.
for (const phase of ['lookup', 'delivery']) {
  for (const failed of [false, true]) {
    for (const undo of [false, true]) {
      const r = await setup('Win32');
      const label = 'Cancel Save As, edit during ' + phase + ', undo=' + undo + ', failure=' + failed;
      let deliver, finishPrint, pending;
      r.delivery = new Promise((resolve, reject) => {
        deliver = () => failed ? reject(Error('Printer failed')) : resolve('ok');
      });
      if (phase === 'lookup') {
        r.edit('A');
        finishPrint = await quickPrint(r);
      } else {
        const nativeOptions = { printer: 'Office', pages: 'all', usesystemdialog: false };
        pending = r.bridge.sandbox.AscDesktopEditor.Print(JSON.stringify({ nativeOptions }));
        await tick();
        r.edit('A');
      }
      if (undo) r.undo();
      await tick();
      const writing = r.save();
      await tick();
      if (finishPrint) {
        check(results, label + ': picker waits for lookup', !r.picks.length);
        pending = finishPrint(false);
        await tick();
      }
      r.picks[0]?.(null);
      await tick();
      const preserved = () => r.modified === !undo && r.history.UserSavedIndex === 0 &&
        r.history.Have_Changes(undefined, true) === !undo && r.disk === 'original' &&
        r.bridge.run('_eoUnsavedChanges') === !undo && r.bridge.run('!!_eoUnwritten') === !undo;
      check(results, label + ': original save point restored before delivery ends',
        r.printed && r.picks.length === 1 && preserved() &&
        r.bridge.run('AscDesktopEditor._isPrinting && !_eoWrites.size && _eoSavesPending === 1'));
      if (r.printed) deliver();
      await pending;
      r.picks[0]?.(null);
      await writing;
      await tick();
      await r.bridge.run('_eoRequestClose(true)');
      check(results, label + ': only the undone document closes without prompting',
        preserved() && r.exits === Number(undo) && r.bridge.run('!_eoSavesPending && !_eoPrintRunning'));
      r.stop();
    }
  }
}

// The first picker has restored X. Its release acknowledgment is delayed,
// but an undo here must count before the next picker captures the mark.
for (const failed of [false, true]) {
  for (const editAgain of [false, true]) {
    let nextId = 0, release, deliver;
    const r = await setup('Win32', {
      set_save_pending: ({ pending, id }) => {
        if (pending) return ++nextId;
        if (id === 2) return new Promise(resolve => { release = resolve; });
        return null;
      },
    });
    const label = 'Undo during save release, edit again=' + editAgain + ', failure=' + failed;
    r.delivery = new Promise((resolve, reject) => {
      deliver = () => failed ? reject(Error('Printer failed')) : resolve('ok');
    });
    const nativeOptions = { printer: 'Office', pages: 'all', usesystemdialog: false };
    const printing = r.bridge.sandbox.AscDesktopEditor.Print(JSON.stringify({ nativeOptions }));
    await tick();
    r.edit('X');
    const first = r.save();
    await tick();
    r.picks[0]?.(null);
    await tick();
    check(results, label + ': the first cancellation restored the pending edit',
      r.printed && release && r.modified && r.history.UserSavedIndex === 0 &&
      r.bridge.run('!!_eoUnwritten && _eoWrites.size === 1 && _eoSavesPending === 1'));
    r.undo();
    await tick();
    check(results, label + ': only print protects Close after undo',
      !r.modified && r.bridge.run('!_eoUnsavedChanges && !_eoUnwritten && _eoHasUnsavedChanges()'));
    if (editAgain) r.edit('Y');
    release?.();
    await first;
    const second = r.save();
    await tick();
    r.picks[1]?.(null);
    await second;
    check(results, label + ': a second cancellation preserves exactly the current edits',
      r.picks.length === 2 && r.modified === editAgain && r.bridge.run('!!_eoUnwritten') === editAgain &&
      r.bridge.run('_eoUnsavedChanges') === editAgain && r.bridge.run('_eoSavesPending === 1 && !_eoWrites.size'));
    deliver();
    await printing;
    await r.bridge.run('_eoRequestClose(true)');
    check(results, label + ': a clean close is possible only without the new edit',
      r.exits === Number(!editAgain) && r.disk === 'original' && r.modified === editAgain &&
      r.history.UserSavedIndex === 0 && r.history.Have_Changes(undefined, true) === editAgain);
    r.stop();
  }
}

// A completed Save As owns the SDK history, even when the printer is
// still busy. A subsequent edit invalidates a pending Close request.
for (const failed of [false, true]) {
  for (const later of ['edit', 'undo']) {
    const r = await setup('Win32');
    r.edit('A');
    let deliver;
    r.delivery = new Promise((resolve, reject) => {
      deliver = () => failed ? reject(Error('Printer failed')) : resolve('ok');
    });
    const finishPrint = await quickPrint(r);
    const pending = finishPrint(false);
    await tick();
    const label = 'Save As before ' + (failed ? 'printer failure' : 'delivery') + ', then ' + later;
    const writing = r.save();
    await tick();
    r.picks[0]?.(target);
    await tick();
    check(results, label + ': the saved point advances before delivery ends',
      r.printed && r.disk === 'A' && r.history.UserSavedIndex === 1 && !r.modified &&
      r.bridge.run('AscDesktopEditor._isPrinting && !_eoWrites.size && !_eoUnsavedChanges'));
    const closing = r.bridge.run('_eoRequestClose(true)');
    await tick();
    r.edit('B');
    if (later === 'undo') r.undo();
    await tick();
    const dirty = later === 'edit';
    check(results, label + ': the delivery guards Close but does not own the modified flag',
      !r.exits && r.modified === dirty && r.bridge.run('_eoUnsavedChanges') === dirty);
    deliver();
    await pending;
    // Allow a bridge that held the save until delivery to finish, too.
    r.picks[0]?.(target);
    await writing;
    await closing;
    check(results, label + ': only the save moved history, the stale Close was refused',
      !r.exits && r.disk === 'A' && r.history.UserSavedIndex === 1 &&
      r.history.Have_Changes(undefined, true) === dirty && r.modified === dirty &&
      r.bridge.run('_eoUnsavedChanges') === dirty);
    if (dirty) r.undo();
    await tick();
    await r.bridge.run('_eoRequestClose(true)');
    check(results, label + ': Close works again at the saved point', r.exits === 1 && !r.modified);
    r.stop();
  }
}

for (const injectStaleIndex of [false, true]) {
  const r = await setup();
  r.edit('A');
  const first = r.save();
  await tick();
  const label = injectStaleIndex ? 'stale index' : 'refused save';
  if (injectStaleIndex) {
    // Inject the stale state independently of the SDK's refusal guard.
    r.editor.LastUserSavedIndex = r.history.Index;
  } else {
    r.editor.canSave = false;
    r.editor.asc_Save(false, true);
    check(results, 'SDK patch 0015 keeps the original restore point on refusal',
      r.editor.LastUserSavedIndex === 0 && r.picks.length === 1 && r.editor.write === first);
  }
  r.edit('B');
  r.picks[0](null);
  await first;
  r.undo();
  await tick();
  check(results, label + ' - undo B after the cancellation leaves A unsaved',
    r.history.UserSavedIndex === 0 && r.modified && r.disk === 'original');
  r.undo();
  await tick();
  check(results, label + ' - undo A reaches the original and is clean', !r.modified);
  r.stop();
}

{
  const r = await setup();
  r.edit('A');
  const first = r.save();
  await tick();
  r.undo();
  r.edit('B');
  r.edit('C');
  const second = r.save();
  r.picks[0](target);
  await first;
  await tick();
  r.picks[1](null);
  await second;
  r.undo();
  await tick();
  r.bridge.emit('confirm-close');
  await tick();
  check(results, 'A on disk cannot mark B at the reused history index clean',
    r.disk === 'A' && r.history.Points[r.history.Index].bytes === 'B' &&
    r.history.Have_Changes(undefined, true) && r.modified && !r.exits);
  const retry = r.save();
  await tick();
  r.picks[2](target);
  await retry;
  await tick();
  check(results, 'a successful write of the replacement branch clears its mark',
    r.disk === 'B' && !r.history.Have_Changes(undefined, true) && !r.modified);
  r.stop();
}

{
  const r = await setup();
  r.edit('A');
  const first = r.save();
  await tick();
  let copy;
  r.bridge.sandbox._eoRequestExport(() => { copy = r.save(); });
  r.picks[0](target);
  await first;
  await tick();
  r.picks[1]({ token: 'copy', name: 'copy.docx' });
  await copy;
  await tick();
  check(results, 'a queued export of the saved point cannot invent a new edit',
    r.disk === 'A' && !r.modified && !r.history.Have_Changes(undefined, true));
  r.stop();
}

// Local autosave resets SavedIndex, reports the document as still modified
// and prepends a description to the current point. It never writes the file.
function installRecovery(r, forced) {
  const { editor, history } = r;
  editor.canSave = true;
  editor.IsUserSave = false;
  history.ForceSave = forced;
  const timer = editor._autoSaveInner = function() {
    if (history.Have_Changes(true)) this.asc_Save(true);
  };
  r.recoveries = 0;
  const onSave = editor._onSaveCallback;
  editor._onSaveCallback = function() {
    if (this.IsUserSave) return onSave.call(this);
    r.recoveries++;
    // Send_Changes describes only points after the recovery index.
    // Undoing a recovered edit trims the batch without changing older points.
    const first = history.SavedIndex === null ? 0 : history.SavedIndex + 1;
    for (let i = first; i <= history.Index; i++) {
      const items = history.Points[i].Items;
      if (items[0]?.description) items.shift();
      items.unshift({ description: true });
    }
    history.Reset_SavedIndex(false);
    this.UpdateInterfaceState();
    this.canSave = true;
  };
  return timer;
}

async function quickPrint(r) {
  const printing = r.bridge.sandbox.AscDesktopEditor.Print(JSON.stringify({ nativeOptions: { quickPrint: true } }));
  await tick();
  return async failed => {
    if (failed) r.queues.reject(Error('lookup timed out'));
    else r.queues.resolve(JSON.stringify([{ Name: 'Office', IsDefault: true }]));
    await printing;
    await tick();
  };
}

for (const failed of [false, true]) {
  const label = failed ? 'Windows timeout' : 'Windows print';
  for (const action of ['clean', 'undo', 'edit']) {
    const r = await setup('Win32');
    if (action === 'undo') r.edit('A');
    const finishPrint = await quickPrint(r);
    if (action === 'undo') r.undo();
    if (action === 'edit') r.edit('A');
    await finishPrint(failed);
    const dirty = action === 'edit';
    check(results, label + ' preserves the user save point after ' + action,
      !!r.printed === !failed && r.modified === dirty && r.history.UserSavedIndex === 0 &&
      r.history.Have_Changes(undefined, true) === dirty);
    if (dirty) r.undo();
    r.edit('B');
    r.undo();
    await tick();
    await r.bridge.run('_eoRequestClose(true)');
    check(results, label + ' permits a clean close after another edit and undo - ' + action,
      !r.modified && r.exits === 1 && r.disk === 'original');
    r.stop();
  }

  for (const editAgain of [false, true]) {
    const r = await setup('Win32');
    installRecovery(r, false);
    r.edit('A');
    r.editor._autoSaveInner();
    const finishPrint = await quickPrint(r);
    r.undo();
    await tick();
    let prompts = 0;
    r.bridge.sandbox.__TAURI__.dialog.message = async (_, { buttons }) => {
      if (buttons?.yes) prompts++;
      return buttons?.cancel;
    };
    const closing = r.bridge.run('_eoRequestClose(true)');
    r.editor._autoSaveInner();
    if (editAgain) r.edit('B');
    await finishPrint(failed);
    await closing;
    check(results, label + ' after undoing a recovered edit' + (editAgain ? ' then editing' : ''),
      r.recoveries === 2 && r.history.SavedIndex === 0 && r.history.UserSavedIndex === 0 &&
      !prompts && r.exits === Number(!editAgain) && r.modified === editAgain && r.disk === 'original');
    r.stop();
  }

  for (const action of ['save', 'forced', 'cancel', 'edit']) {
    const r = await setup('Win32');
    r.edit('A');
    const timer = installRecovery(r, action === 'forced');
    let prompts = 0;
    r.bridge.sandbox.__TAURI__.dialog.message = async (_, { buttons }) => {
      if (!buttons?.yes) return;
      prompts++;
      r.editor._autoSaveInner();
      return action === 'cancel' ? buttons.cancel : buttons.yes;
    };
    const finishPrint = await quickPrint(r);
    const closing = r.bridge.run('_eoRequestClose(true)');
    r.editor._autoSaveInner();
    if (action === 'edit') {
      r.edit('B');
      r.editor._autoSaveInner();
    }
    await tick();
    check(results, label + ' holds close during recovery - ' + action,
      !prompts && !r.picks.length && !r.exits && r.modified);
    await finishPrint(failed);
    const saved = action === 'save' || action === 'forced';
    if (r.picks.length) r.picks[0](target);
    await closing;
    await tick();
    check(results, label + ' with recovery during close - ' + action,
      prompts === Number(action !== 'edit') && r.recoveries === (action === 'edit' ? 2 : 1) &&
      r.editor._autoSaveInner === timer && r.picks.length === Number(saved) &&
      r.exits === Number(saved) && r.disk === (saved ? 'A' : 'original') && r.modified === !saved);
    r.stop();
  }
}

// Let the recovery timer tick while the native close dialog is up.
for (const choice of ['yes', 'no', 'cancel', 'edit before discard', 'edit before save',
  'undo then save', 'undo then discard', 'undo then cancel', 'undo then edit', 'dialog error']) {
  const r = await setup();
  r.edit('A');
  const { editor, history, bridge } = r;
  const forced = choice.startsWith('undo') || choice === 'dialog error';
  const timer = installRecovery(r, forced);
  let prompts = 0;
  bridge.sandbox.__TAURI__.dialog.message = async (_, { buttons }) => {
    prompts++;
    editor._autoSaveInner();
    if (choice === 'dialog error') throw Error('dialog failed');
    if (forced) {
      editor._autoSaveInner();
      if (choice === 'undo then edit') {
        r.edit('B');
        editor._autoSaveInner();
        return buttons.no;
      }
      return choice === 'undo then save' ? buttons.yes : choice === 'undo then discard' ? buttons.no : buttons.cancel;
    }
    if (choice.startsWith('edit')) {
      r.edit('B');
      return choice.endsWith('discard') ? buttons.no : buttons.yes;
    }
    return buttons[choice];
  };
  bridge.emit('confirm-close');
  await tick();
  const saved = choice === 'yes' || choice === 'undo then save';
  const shouldClose = saved || choice === 'no' || choice === 'undo then discard';
  const picked = r.picks.length;
  if (picked) r.picks[0](target);
  await tick();
  check(results, 'recovery during close - ' + choice,
    prompts === 1 && r.recoveries === (choice === 'undo then edit' ? 2 : 1) &&
    editor._autoSaveInner === timer && picked === Number(saved) &&
    r.exits === Number(shouldClose) && r.disk === (saved ? 'A' : 'original') &&
    (shouldClose || (r.modified && history.UserSavedIndex === 0)));
  r.stop();
}

finish(results);
