// Run: node scripts/test-bridge-save-interleavings.mjs [path/to/bridge.js]
// Rust reads the most recent Editor.bin when x2t converts it. Keep one shared
// buffer in this fake, two named destinations and the original file.
import { check, finish, loadBridge } from './bridge-test-harness.mjs';
const results = [];
const tick = () => new Promise(resolve => setImmediate(resolve));
function held() {
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}

async function setup({ pdf = false } = {}) {
  const run = {
    file: 'original', disk: { original: 'disk' }, bytes: 'disk', pending: 0, dirty: false,
    exits: 0, prompts: 0, marked: 0, ended: [], picked: [], prints: [], reports: [],
  };
  let nextSave = 0;
  const live = new Set();
  run.resetPending = () => { live.clear(); run.pending = 0; };
  const bridge = await loadBridge({ invoke: {
    current_document: () => ({ token: run.file, name: run.file + '.docx' }),
    set_save_pending: ({ pending, id }) => {
      if (pending) live.add(++nextSave);
      // The old protocol decremented the count without naming a save.
      else live.delete(id ?? live.values().next().value);
      run.pending = live.size;
      return pending ? nextSave : null;
    },
    set_document_modified: ({ modified }) => { run.dirty = modified; run.reports.push(modified); },
    write_editor_bin: ({ data }) => { run.shared = Buffer.from(data, 'base64').toString(); return 'ok'; },
    save_file: () => {
      if (run.wait) return run.wait.promise;
      run.disk[run.file] = run.shared;
      return 'ok';
    },
    pick_save_target: () => { const dialog = held(); run.picked.push(dialog); return dialog.promise; },
    save_file_as: ({ token, copy }) => {
      run.disk[token] = run.shared;
      if (!copy) run.file = token;
      return copy ? 'copy' : 'ok';
    },
    save_pdf: ({ token }) => { if (token) run.file = token; run.disk[run.file] = 'PDF'; return 'ok'; },
    print_document: () => { run.prints.push(run.shared); },
    print_with_system_dialog: () => 'cancelled',
    recovery_mark_saved: () => { run.marked++; },
    force_close: () => { run.exits++; },
    close_document: () => { run.exits++; },
  } });
  bridge.sandbox.location = { reload() {} };
  bridge.sandbox.__TAURI__.dialog = {
    message: async (text, { buttons }) => {
      if (buttons) { run.prompts++; return buttons.cancel; }
      if (run.errorDialog) await run.errorDialog.promise;
    },
  };
  const desktop = bridge.sandbox.AscDesktopEditor;
  const history = {
    Index: 0, UserSavedIndex: 0, Points: [{ Items: [{}] }],
    Have_Changes() { return this.Index !== this.UserSavedIndex; },
  };
  const api = {
    asc_nativeGetFile: () => run.bytes,
    getDocumentRenderer: () => ({ Save: () => new Uint8Array([1]) }),
  };
  desktop._currentDocType = pdf ? 'pdf' : 'word';
  desktop._editorWindow = {
    Asc: { editor: api }, AscCommon: { History: history },
    DesktopOfflineAppDocumentEndSave(code) {
      run.ended.push(code);
      if (code) history.UserSavedIndex = api.LastUserSavedIndex;
      api.LastUserSavedIndex = undefined;
      desktop.onDocumentModifiedChanged(history.Have_Changes());
    },
  };
  run.edit = text => {
    run.bytes = text;
    history.Index++;
    history.Points[history.Index] = { Items: [{}] };
    desktop.onDocumentModifiedChanged(true);
  };
  run.save = (asNew = true) => {
    api.LastUserSavedIndex = history.UserSavedIndex;
    history.UserSavedIndex = history.Index;
    desktop.onDocumentModifiedChanged(false);
    return desktop.LocalFileSave(asNew ? 'saveas=true' : '', '', null, 65, '');
  };
  run.quit = () => {
    if (run.pending || run.dirty) bridge.emit('confirm-close');
    else run.exits++;
  };
  run.replace = () => {
    desktop._editorWindow.Asc.editor = {};
    desktop._editorWindow.AscCommon.History = {};
    desktop.onDocumentModifiedChanged(false);
  };
  return Object.assign(run, { desktop, history, bridge, stop: bridge.stopTimers });
}

const target = token => ({ token, name: token + '.docx' });
for (const other of ['save', 'print', 'in-place']) {
  const r = await setup();
  r.edit('revision A');
  const first = r.save();
  await tick();
  r.edit('revision B');
  const second = other === 'print' ? r.desktop.Print() : r.save(other === 'save');
  await tick();
  const protectedA = r.shared === 'revision A' && r.disk.original === 'disk';
  r.picked[0].resolve(target('A'));
  await first;
  await tick();
  if (r.picked[1]) r.picked[1].resolve(target('B'));
  await second;
  await tick();
  check(results, other + ': A contains only revision A and the original is untouched',
    protectedA && r.disk.A === 'revision A' && r.disk.original === 'disk', JSON.stringify(r.disk));
  if (other === 'save') check(results, 'B receives its own bytes, becomes current and is clean',
    r.disk.B === 'revision B' && r.file === 'B' && !r.pending && !r.dirty && !r.history.Have_Changes());
  if (other === 'print') check(results, 'print sees B and leaves it modified',
    r.prints.join() === 'revision B' && r.dirty && !r.marked);
  if (other === 'in-place') check(results, 'late implicit save cannot silently target a different file',
    r.dirty || r.disk.B === 'revision B');
  r.stop();
}

for (const fail of [false, true]) {
  const r = await setup();
  r.edit('unsaved');
  if (fail) r.wait = held();
  const save = r.save(!fail);
  await tick();
  if (fail) r.wait.reject(Error('disk full'));
  else r.picked[0].resolve(null);
  await save;
  r.desktop.onDocumentModifiedChanged(false);
  await tick();
  r.quit();
  await tick();
  r.desktop.execCommand('go:folder');
  await tick();
  check(results, (fail ? 'failure' : 'cancel') + ': late clean cannot authorize either close',
    r.dirty && !r.pending && !r.exits && r.prompts === 2 && !r.marked);
  r.history.Index = 0;
  r.desktop.LocalFileSetModified(false);
  await tick();
  check(results, 'real undo after an unsuccessful save clears both flags',
    !r.dirty && !r.bridge.run('_eoHasUnsavedChanges()'));
  r.stop();
}

{
  const r = await setup();
  const save = r.save();
  await tick();
  r.quit();
  await tick();
  check(results, 'clean Save As holds native Quit without claiming edits',
    !r.exits && r.pending === 1 && !r.dirty && !r.prompts);
  r.picked[0].resolve(null);
  await save;
  await tick();
  check(results, 'clean picker cancelled: keep open, still clean', !r.exits && !r.dirty && !r.pending);
  r.stop();
}

{
  const r = await setup({ pdf: true });
  r.edit('edited PDF');
  let save;
  r.bridge.sandbox._eoRequestExport(() => { save = r.save(); });
  await tick();
  r.picked[0]?.resolve({ token: 'copy', name: 'other.pdf' });
  await save;
  check(results, 'PDF export cannot switch files or clean the editor',
    r.dirty && r.history.Have_Changes() && r.file === 'original' && r.disk.original === 'disk' && !r.pending);
  r.stop();
}

for (const when of ['failure', 'dialog', 'cancel']) {
  const r = await setup();
  r.edit('old');
  r.wait = held();
  if (when === 'dialog') r.errorDialog = held();
  const save = r.save(when === 'cancel');
  await tick();
  if (when === 'dialog') {
    r.wait.reject(Error('disk full'));
    await tick();
  }
  r.replace();
  await tick();
  const reports = r.reports.length;
  if (when === 'failure') r.wait.reject(Error('disk full'));
  if (when === 'dialog') r.errorDialog.resolve();
  if (when === 'cancel') r.picked[0].resolve(null);
  await save;
  await tick();
  check(results, when + ' from an old editor never ends a save in its successor',
    !r.dirty && r.ended.length === 0 && !r.pending && reports === r.reports.length);
  r.stop();
}
// The host command also takes a place in the queue. A print requested
// between two saves must not wait for the save behind it.
{
  const r = await setup();
  r.edit('first');
  const first = r.save();
  await tick();
  r.edit('second');
  r.desktop.Print();
  r.desktop.execCommand('saveas');
  await tick();
  const protectedA = r.shared === 'first' && r.picked.length === 1;
  r.picked[0].resolve(target('first'));
  await first;
  await tick();
  check(results, 'Save As, Print, host saveas progresses without a circular wait',
    protectedA && r.prints.join() === 'second' && !!r.picked[1]);
  r.picked[1]?.resolve(target('second'));
  await tick();
  check(results, 'host saveas keeps each destination and releases the print',
    r.disk.original === 'disk' && r.disk.first === 'first' && r.disk.second === 'second' &&
    r.pending === 0 && !r.desktop._isPrinting);
  r.stop();
}

{
  const r = await setup();
  r.edit('not on disk');
  const first = r.save();
  await tick();
  r.edit('also not on disk');
  const second = r.save();
  await tick();
  r.picked[0].resolve(null);
  await first;
  await tick();
  r.picked[1]?.resolve(null);
  await second;
  check(results, 'both pickers cancelled: the original saved index survives',
    r.history.UserSavedIndex === 0 && r.dirty && !r.pending && !r.marked);
  r.history.Index = 0;
  r.desktop.onDocumentModifiedChanged(false);
  await tick();
  check(results, 'undo to the original after overlapping cancellations is clean', !r.dirty);
  r.stop();
}

{
  const r = await setup();
  r.edit('undone');
  r.history.Index = 0;
  r.desktop.onDocumentModifiedChanged(false);
  await tick();
  const save = r.save();
  await tick();
  r.picked[0].resolve(null);
  await save;
  await tick();
  check(results, 'cancelling a clean Save As after undo invents no edit', !r.dirty && !r.pending);
  r.stop();
}

{
  const r = await setup();
  const save = r.save();
  await tick();
  const print = r.desktop.Print();
  r.quit();
  await tick();
  r.picked[0].resolve(null);
  await Promise.all([save, print]);
  await tick();
  check(results, 'a waiting print cannot hide a cancelled clean Save As from Quit',
    !r.exits && !r.pending && !r.dirty && !r.prompts);
  r.quit();
  check(results, 'the next clean Quit works', r.exits === 1);
  r.stop();
}

{
  const r = await setup();
  const a = r.save();
  await tick();
  r.replace();
  r.resetPending();
  r.desktop._editorWindow.Asc.editor.asc_nativeGetFile = () => 'new editor';
  const b = r.desktop.LocalFileSave('saveas=true', '', null, 65, '');
  r.picked[0].resolve(null);
  await a;
  await tick();
  r.quit();
  check(results, 'the old save cannot release the new document’s pending picker',
    r.pending === 1 && !r.exits && r.shared === 'new editor');
  r.picked[1].resolve(null);
  await b;
  await tick();
  check(results, 'the new picker releases only itself and stays open after cancellation',
    !r.pending && !r.exits && !r.dirty);
  r.stop();
}

finish(results);
