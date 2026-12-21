// Exercise the real bridge. Only sdkjs, the webview and the IPC boundary
// are simulated. Run: node scripts/test-bridge-save-on-close.mjs [bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];
const settle = () => new Promise(resolve => setImmediate(resolve));
const routes = {
  window: ({ bridge }) => bridge.emit('confirm-close'),
  file: ({ desktop }) => desktop.execCommand('editor:event', '{"action":"file:close"}'),
  home: ({ desktop }) => desktop.execCommand('title:button', '{"click":"home"}'),
  folder: ({ desktop }) => desktop.execCommand('go:folder'),
};

async function open(options = {}) {
  const run = { prompts: [], writes: [], exits: [], modified: false, marked: 0, pending: 0, flags: [] };
  const bridge = await loadBridge({
    platform: options.platform,
    invoke: {
      set_document_modified: ({ modified }) => {
        run.modified = modified;
        run.flags.push(modified || run.pending > 0);
      },
      set_save_pending: ({ pending }) => { run.pending += pending ? 1 : -1; },
      current_document: () => options.newFile ? null : { token: 'original', name: 'notes.docx' },
      pick_save_target: () => options.target,
      write_editor_bin: ({ data }) => { run.bin = Buffer.from(data, 'base64').toString(); return 'ok'; },
      save_file: () => { run.writes.push(run.bin); return options.write ? options.write() : 'ok'; },
      save_file_as: args => { run.writes.push(run.bin); run.target = args; return options.write ? options.write() : 'ok'; },
      save_pdf: args => { run.writes.push(args.data); return options.write ? options.write() : 'ok'; },
      recovery_mark_saved: () => { run.marked++; },
      recovery_end: () => options.endRecovery?.(),
      close_document: () => run.exits.push('start'),
      force_close: () => run.exits.push('window'),
    },
  });
  const desktop = bridge.sandbox.AscDesktopEditor;
  const api = {
    asc_nativeGetFile: () => options.empty ? null : 'edited content',
    getDocumentRenderer: () => ({ Save: () => new Uint8Array([1, 2]) }),
    asc_Save() {
      if (options.refuse) return false;
      // sdkjs reports "saved" before it calls LocalFileSave.
      desktop.onDocumentModifiedChanged(false);
      desktop.LocalFileSave('', '', null, 65, '');
    },
  };
  const history = { Index: 0, Points: [{ Items: [{}] }] };
  desktop._editorWindow = {
    Asc: { editor: api },
    AscCommon: { History: history },
    DesktopOfflineAppDocumentEndSave: code => desktop.onDocumentModifiedChanged(code !== 0),
  };
  desktop._currentDocType = options.type || 'word';
  bridge.sandbox.location = { reload() {} };
  bridge.sandbox.__TAURI__.dialog = {
    confirm: async () => false,
    message: async (text, { buttons }) => {
      if (!buttons) return;
      run.prompts.push(buttons);
      return options.answer ? options.answer(buttons) : buttons.yes;
    },
  };
  if (!options.clean) desktop.onDocumentModifiedChanged(true);
  return Object.assign(run, { api, desktop, bridge, history, stop: bridge.stopTimers });
}

for (const [name, close] of Object.entries(routes)) {
  let completed;
  const run = await open({ write: () => new Promise(resolve => { completed = resolve; }) });
  close(run);
  routes.window(run);
  await settle();
  const buttons = run.prompts[0];
  check(results, name + ' asks once and waits for the edited bytes', run.prompts.length === 1 &&
    buttons.yes === 'Save' && buttons.no === 'Don’t save' && buttons.cancel === 'Cancel' &&
    run.writes.join() === 'edited content' && !run.exits.length && run.flags.every(Boolean));
  completed?.('ok');
  await settle();
  check(results, name + ' closes once after success', run.exits.join() === (name === 'window' ? 'window' : 'start'));
  run.stop();
}

for (const [label, options] of Object.entries({
  cancel: { answer: b => b.cancel }, escape: { answer: () => 'Cancel' },
  unknown: { answer: () => false }, dismissed: { answer: () => undefined },
  unavailable: { answer: () => { throw Error('dialog failed'); } },
  'Save As cancelled': { newFile: true }, 'editor declined': { refuse: true },
  'empty serialization': { empty: true }, 'write failed': { write: () => { throw Error('disk full'); } },
  'no confirmation': { write: () => undefined },
  'PDF export': { newFile: true, target: { token: 'copy', name: 'copy.pdf' } },
  'copy only': { newFile: true, target: { token: 'copy', name: 'copy.dotx' }, write: () => 'copy' },
})) {
  const run = await open(options);
  routes.window(run);
  await settle();
  check(results, label + ' keeps changes and recovery', !run.exits.length && run.modified && !run.marked &&
    (!options.answer || !run.writes.length));
  run.stop();
}

for (const name of ['discard', 'new', 'pdf']) {
  const run = await open({
    newFile: name === 'new', target: { token: 'picked', name: 'picked.docx' },
    answer: b => name === 'discard' ? b.no : b.yes, type: name === 'pdf' ? 'pdf' : 'word',
  });
  routes.window(run);
  await settle();
  check(results, name + ' closes with the requested outcome', run.exits.join() === 'window' &&
    (name === 'discard' ? !run.writes.length : name === 'pdf' ? run.writes.join() === 'AQI=' :
      run.target?.token === 'picked' && !run.target.copy && run.writes.join() === 'edited content'));
  run.stop();
}

for (const action of ['modified', 'history', 'replacement', 'pending']) {
  let completed;
  const run = await open({ platform: 'MacIntel', write: () => new Promise(resolve => { completed = resolve; }) });
  if (action === 'pending') run.api.asc_Save();
  routes.window(run);
  await settle();
  if (action === 'modified') run.desktop.LocalFileSetModified(true);
  if (action === 'history') run.history.Points[0].Items.push({});
  if (action === 'replacement') run.desktop._editorWindow.Asc.editor = {};
  const waiting = !run.exits.length && run.writes.length === 1;
  completed?.('ok');
  await settle();
  check(results, action + ' during save', waiting && (action === 'pending' ?
    !run.prompts.length && run.exits.join() === 'window' :
    !run.exits.length && !run.marked && (action === 'replacement' || run.modified)));
  run.stop();
}

for (const accept of [true, false]) {
  const run = await open({ type: 'cell', clean: true });
  const states = { editStart: 1, editEnd: 0 };
  run.desktop._editorWindow.Asc.c_oAscCellEditorState = states;
  const callbacks = {};
  run.api.asc_registerCallback = (name, callback) => { callbacks[name] = callback; };
  run.api.asc_closeCellEditor = () => {
    if (!accept) return false;
    run.api.asc_nativeGetFile = () => 'committed cell';
    callbacks.asc_onEditCell(states.editEnd);
    run.desktop.onDocumentModifiedChanged(true);
    return true;
  };
  run.desktop.CreateEditorApi(run.api);
  callbacks.asc_onEditCell?.(states.editStart);
  check(results, 'active cell gates native Quit', run.modified);
  routes.window(run);
  await settle();
  check(results, accept ? 'Save commits the active cell' : 'invalid cell stays open',
    accept ? run.exits.join() === 'window' && run.writes.join() === 'committed cell' :
      run.modified && !run.exits.length && !run.writes.length);
  run.stop();
}

for (const lang of ['es', 'fr', 'de', 'it', 'pt', 'ru', 'uk', 'zh', 'ja']) {
  const run = await open({ answer: b => b.cancel });
  run.bridge.sandbox._eoCurrentLang = lang;
  routes.window(run);
  await settle();
  const b = run.prompts[0];
  check(results, lang + ' localized dismissal', !!b && new Set([b.yes, b.no, b.cancel]).size === 3 &&
    b.no !== 'Don’t save' && !run.exits.length && !run.writes.length);
  run.stop();
}

{
  let reply;
  const run = await open({ type: 'slide', answer: b => new Promise(resolve => { reply = () => resolve(b.no); }) });
  routes.home(run);
  run.desktop.onDocumentModifiedChanged(true);
  reply?.();
  await settle();
  check(results, 'a late discard cannot drop newer changes', !run.exits.length && run.modified);
  run.stop();
}

{
  const run = await open({ type: 'slide', newFile: true, target: { token: 'picked', name: 'recovered.pptx' }, clean: true });
  run.bridge.run("_recoveryMarkModified('recovered.pptx')");
  routes.home(run);
  await settle();
  check(results, 'recovered presentation follows Save As', run.exits.join() === 'start' &&
    run.target?.token === 'picked' && run.writes.join() === 'edited content' && run.marked === 1);
  run.stop();
}

{
  const run = await open();
  delete run.desktop._editorWindow.DesktopOfflineAppDocumentEndSave;
  routes.window(run);
  await settle();
  check(results, 'missing EndSave keeps recovery and the window', run.writes.length === 1 &&
    run.modified && !run.marked && !run.exits.length);
  run.stop();
}

{
  const run = await open();
  run.api.WordControl = { m_oLogicDocument: { IsViewModeInReview: () => true } };
  routes.window(run);
  await settle();
  check(results, 'review preview is never serialized', !run.writes.length && !run.exits.length && run.modified);
  run.stop();
}

{
  let complete;
  const run = await open({ target: { token: 'export', name: 'export.docx' },
    write: () => new Promise(resolve => { complete = resolve; }) });
  run.bridge.sandbox._eoRequestExport(() => run.api.asc_Save());
  routes.home(run);
  await settle();
  const waiting = run.target?.copy && !run.exits.length;
  complete?.('copy');
  await settle();
  check(results, 'a pending export cannot authorize closing', waiting && run.modified &&
    !run.exits.length && !run.marked);
  run.stop();
}

{
  let attached = true;
  let finishRecovery;
  let removedAtRequest = false;
  const run = await open({
    endRecovery() {
      removedAtRequest = !attached;
      return new Promise(resolve => { finishRecovery = resolve; });
    },
  });
  const frame = { remove() { attached = false; } };
  run.bridge.sandbox.document.querySelectorAll = selector => selector === 'iframe' && attached ? [frame] : [];
  routes.home(run);
  await settle();
  check(results, 'Home removes the editable frame before requesting recovery cleanup',
    removedAtRequest && !attached && !run.exits.length && run.writes.length === 1);
  routes.file(run);
  finishRecovery?.();
  await settle();
  check(results, 'Home finishes once after recovery cleanup', run.exits.join() === 'start' && run.prompts.length === 1);
  run.stop();
}

// A spreadsheet save, even one meant only for recovery, would commit an
// active cell. A leftover user-save flag would request a disk write.
for (const guard of ['cell', 'shape', 'user save', 'busy', 'pdf', 'no user-save mode']) {
  const run = await open({ type: guard === 'pdf' ? 'pdf' : 'cell', answer: b => b.cancel });
  let calls = 0;
  run.api.asc_Save = () => { calls++; };
  run.api.canSave = guard !== 'busy';
  run.api.IsUserSave = guard === 'user save';
  run.api.asc_getCellEditMode = () => guard === 'cell';
  run.api.asc_getIsTrackShape = () => guard === 'shape';
  run.history.Is_UserSaveMode = () => guard !== 'no user-save mode';
  run.history.Have_Changes = () => true;
  routes.home(run);
  await settle();
  check(results, guard + ' prevents a speculative save before Cancel',
    calls === 0 && run.prompts.length === 1 && run.modified && !run.exits.length);
  run.stop();
}

for (const type of ['cell', 'slide']) {
  let recovered = false;
  const run = await open({ type, answer: b => {
    if (!recovered) run.api.asc_Save(true);
    return b.yes;
  } });
  run.api.canSave = true;
  run.api.IsUserSave = false;
  run.api.asc_getCellEditMode = run.api.asc_getIsTrackShape = () => false;
  run.history.Is_UserSaveMode = () => true;
  run.history.Have_Changes = () => !recovered;
  const save = run.api.asc_Save;
  run.api.asc_Save = recovery => {
    if (!recovery) return save();
    recovered = true;
    run.desktop.onDocumentModifiedChanged(true);
  };
  routes.file(run);
  await settle();
  check(results, type + ' recovery notification cannot swallow Save on close',
    recovered && run.prompts.length === 1 && run.writes.join() === 'edited content' && run.exits.join() === 'start');
  run.stop();
}

finish(results);
