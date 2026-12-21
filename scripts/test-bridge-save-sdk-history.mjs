// Run: node scripts/test-bridge-save-sdk-history.mjs [path/to/bridge.js]
// Run the SDK's history, dirty check, Save and EndSave. Only the history
// points, the UI and the offline coauthoring callbacks are stood in for.
import { check, finish, loadBridge, loadSdkjsSnippet } from './bridge-test-harness.mjs';

const results = [];
const tick = () => new Promise(resolve => setImmediate(resolve));
const local = 'src/sdkjs/word/Local/api.js';

async function setup() {
  const r = { disk: 'original', picks: [], exits: 0, modified: false };
  const bridge = await loadBridge({ invoke: {
    current_document: () => ({ name: 'old.docx' }),
    set_document_modified: ({ modified }) => { r.modified = modified; },
    write_editor_bin: ({ data }) => { r.bin = Buffer.from(data, 'base64').toString(); return 'ok'; },
    pick_save_target: () => new Promise(resolve => r.picks.push(resolve)),
    save_file_as: ({ copy }) => { if (!copy) r.disk = r.bin; return copy ? 'copy' : 'ok'; },
    force_close: () => { r.exits++; },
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
// Let the recovery timer tick while the native close dialog is up.
for (const choice of ['yes', 'no', 'cancel', 'edit before discard', 'edit before save',
  'undo then save', 'undo then discard', 'undo then cancel', 'undo then edit', 'dialog error']) {
  const r = await setup();
  r.edit('A');
  const { editor, history, bridge } = r;
  editor.canSave = true;
  editor.IsUserSave = false;
  const forced = choice.startsWith('undo') || choice === 'dialog error';
  history.ForceSave = forced;
  const timer = editor._autoSaveInner = function() {
    if (history.Have_Changes(true)) this.asc_Save(true);
  };
  let recoveries = 0;
  let prompts = 0;
  const onSave = editor._onSaveCallback;
  editor._onSaveCallback = function() {
    if (this.IsUserSave) return onSave.call(this);
    recoveries++;
    const items = history.Points[history.Index].Items;
    if (items[0]?.description) items.shift();
    items.unshift({ description: true });
    history.Reset_SavedIndex(false);
    this.UpdateInterfaceState();
    this.canSave = true;
  };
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
    prompts === 1 && recoveries === (choice === 'undo then edit' ? 2 : 1) &&
    editor._autoSaveInner === timer && picked === Number(saved) &&
    r.exits === Number(shouldClose) && r.disk === (saved ? 'A' : 'original') &&
    (shouldClose || (r.modified && history.UserSavedIndex === 0)));
  r.stop();
}

finish(results);
