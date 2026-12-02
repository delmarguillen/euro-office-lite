// Checks the warning before a save writes an ODT, whose writer loses the page
// setup of each section: Ctrl+S of an .odt and a Save As to an .odt ask first,
// with DOCX as the way out. Ctrl+S asks once per document; a Save As always
// asks; Cancel, or any answer that is not one of the two buttons, writes
// nothing and leaves the document modified; one warning at a time.
//
// Run: node scripts/test-bridge-odt-warning.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];
const ODT = 67;
const DOCX = 65;

function deferred() {
  let resolve;
  const promise = new Promise((ok) => { resolve = ok; });
  return { promise, resolve };
}

// A document open as `name`. `answers` are what the warning returns, in order:
// 'docx', 'anyway', 'cancel' (the label of a button), or any other value as is.
// `picks` are what the Save As dialogs return, in order.
async function makeRun({ name = 'Report.odt', answers = [], picks = [] } = {}) {
  const calls = { warnings: [], picked: [], savedInPlace: 0, savedTo: [], endSaves: [], sentModified: [] };
  const open = { name };
  const bridge = await loadBridge({
    invoke: {
      write_editor_bin: () => 'ok',
      current_document: () => (open.name ? { token: 't-open', name: open.name } : null),
      pick_save_target: (args) => { calls.picked.push(args); return picks.shift() || null; },
      save_file: () => { calls.savedInPlace += 1; return 'ok'; },
      save_file_as: (args) => { calls.savedTo.push(args.token); return 'ok'; },
      recovery_mark_saved: () => null,
      set_window_title: () => null,
      set_save_pending: () => null,
      set_document_modified: ({ modified }) => { calls.sentModified.push(modified); return null; },
    },
  });
  const t = (key) => bridge.run(`_t(${JSON.stringify(key)})`);
  const labels = { docx: t('odtWarningDocx'), anyway: t('odtWarningAnyway'), cancel: t('cancel') };
  bridge.sandbox.__TAURI__.dialog = {
    message: (text, options) => {
      calls.warnings.push({ text, options });
      const next = answers.shift();
      if (next && next.promise) return next.promise;
      return Promise.resolve(labels[next] !== undefined ? labels[next] : next);
    },
  };
  bridge.sandbox.AscDesktopEditor._currentDocType = 'word';
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave: (code) => calls.endSaves.push(code),
  };
  // An edit, then the "saved" sdkjs reports as its save begins.
  bridge.sandbox.AscDesktopEditor.onDocumentModifiedChanged(true);
  bridge.sandbox.AscDesktopEditor.onDocumentModifiedChanged(false);
  return { bridge, calls, labels, t, open };
}

function ctrlS(run) {
  return run.bridge.run(`AscDesktopEditor.LocalFileSave('', '', null, ${ODT}, '')`);
}

function saveAs(run, fileType = 0) {
  return run.bridge.run(`AscDesktopEditor.LocalFileSave('saveas=true;', '', null, ${fileType}, '')`);
}

function isModified(run) {
  return run.bridge.sandbox.AscDesktopEditor._isModified === true;
}

// Ctrl+S of an .odt: the warning, as the user sees it.
let run = await makeRun({ answers: ['anyway'] });
await ctrlS(run);
let warning = run.calls.warnings[0] || { options: {} };
check(results, 'Ctrl+S of an .odt asks once before writing', run.calls.warnings.length === 1,
  String(run.calls.warnings.length));
check(results, '... with the message, the title and a warning icon',
  warning.text === run.t('odtWarningMsg') && warning.options.title === run.t('odtWarningTitle')
    && warning.options.kind === 'warning', JSON.stringify(warning));
check(results, '... DOCX first, then ODT anyway, then Cancel',
  JSON.stringify(warning.options.buttons) === JSON.stringify({
    yes: run.labels.docx, no: run.labels.anyway, cancel: run.labels.cancel }),
  JSON.stringify(warning.options.buttons));
check(results, 'ODT anyway saves in place', run.calls.savedInPlace === 1 && run.calls.picked.length === 0,
  JSON.stringify(run.calls));
check(results, '... as a save', run.calls.endSaves.join() === '0', run.calls.endSaves.join());

// Once per document.
await ctrlS(run);
check(results, 'the next Ctrl+S of the same document does not ask again',
  run.calls.warnings.length === 1 && run.calls.savedInPlace === 2, JSON.stringify(run.calls));

// Another document in the same page asks again.
run.bridge.sandbox.AscDesktopEditor._editorWindow.AscCommon = {
  g_oDocumentUrls: { documentUrl: 'ascdesktop://docmedia/other-key' },
};
await ctrlS(run);
check(results, 'another document open in the page asks again', run.calls.warnings.length === 2,
  String(run.calls.warnings.length));

// Cancel, and anything that is not one of the two buttons.
for (const answer of ['cancel', 'Cancel', 'No', undefined, null, 'Something else']) {
  run = await makeRun({ answers: [answer] });
  await ctrlS(run);
  const name = answer === 'cancel' ? 'Cancel' : `the answer ${JSON.stringify(answer)}`;
  check(results, `${name} on Ctrl+S writes nothing`,
    run.calls.savedInPlace === 0 && run.calls.savedTo.length === 0 && run.calls.picked.length === 0,
    JSON.stringify(run.calls));
  check(results, '... ends the save as not saved', run.calls.endSaves.join() === '1', run.calls.endSaves.join());
  check(results, '... and leaves the document modified, in the page and in Rust',
    isModified(run) && run.calls.sentModified[run.calls.sentModified.length - 1] === true,
    run.calls.sentModified.join());
}

// Cancel does not count as an answer for the next Ctrl+S.
run = await makeRun({ answers: ['cancel', 'anyway'] });
await ctrlS(run);
await ctrlS(run);
check(results, 'after Cancel, the next Ctrl+S asks again',
  run.calls.warnings.length === 2 && run.calls.savedInPlace === 1, JSON.stringify(run.calls));

// A dialog that fails to show counts as Cancel.
run = await makeRun();
run.bridge.sandbox.__TAURI__.dialog = { message: () => Promise.reject(new Error('no dialog')) };
await ctrlS(run);
check(results, 'a warning that cannot be shown writes nothing',
  run.calls.savedInPlace === 0 && run.calls.endSaves.join() === '1', JSON.stringify(run.calls));

// One warning at a time.
const held = deferred();
run = await makeRun({ answers: [held] });
const first = ctrlS(run);
await new Promise((resolve) => setTimeout(resolve, 0));
await ctrlS(run);
check(results, 'a second Ctrl+S while the warning is open shows no other warning',
  run.calls.warnings.length === 1, String(run.calls.warnings.length));
check(results, '... saves nothing and ends that save as not saved',
  run.calls.savedInPlace === 0 && run.calls.endSaves.join() === '1', JSON.stringify(run.calls));
held.resolve(run.labels.anyway);
await first;
check(results, '... and the first one goes on with its answer',
  run.calls.savedInPlace === 1 && run.calls.endSaves.join() === '1,0', JSON.stringify(run.calls));

// DOCX from Ctrl+S: Save As proposing DOCX.
run = await makeRun({ answers: ['docx'], picks: [{ token: 't-docx', name: 'Report.docx' }] });
await ctrlS(run);
let picked = run.calls.picked[0] || {};
check(results, 'DOCX on Ctrl+S opens Save As asking for DOCX',
  run.calls.picked.length === 1 && picked.requestedExt === 'docx'
    && JSON.stringify(picked.filters) === JSON.stringify([{ name: 'DOCX', extensions: ['docx'] }]),
  JSON.stringify(run.calls.picked));
check(results, '... writes the DOCX and not the .odt',
  run.calls.savedTo.join() === 't-docx' && run.calls.savedInPlace === 0, JSON.stringify(run.calls));
check(results, '... as a save of the document', run.calls.endSaves.join() === '0', run.calls.endSaves.join());

// An .odt chosen in the Save As that DOCX opened is a new choice: it asks again.
run = await makeRun({ answers: ['docx', 'anyway'], picks: [{ token: 't-odt', name: 'Report.odt' }] });
await ctrlS(run);
check(results, 'DOCX on Ctrl+S, then an .odt chosen in its Save As, asks again',
  run.calls.warnings.length === 2, String(run.calls.warnings.length));
check(results, '... and ODT anyway there writes that .odt',
  run.calls.savedTo.join() === 't-odt' && run.calls.savedInPlace === 0 && run.calls.endSaves.join() === '0',
  JSON.stringify(run.calls));

run = await makeRun({ answers: ['docx', 'cancel'], picks: [{ token: 't-odt', name: 'Report.odt' }] });
await ctrlS(run);
check(results, '... Cancel there writes nothing and leaves the document modified',
  run.calls.warnings.length === 2 && run.calls.savedTo.length === 0 && run.calls.savedInPlace === 0
    && run.calls.endSaves.join() === '1' && isModified(run), JSON.stringify(run.calls));

run = await makeRun({ answers: ['docx', 'docx'],
  picks: [{ token: 't-odt', name: 'Report.odt' }, { token: 't-docx', name: 'Report.docx' }] });
await ctrlS(run);
check(results, '... and DOCX there opens Save As for DOCX again',
  run.calls.picked.length === 2 && run.calls.picked[1].startToken === 't-odt'
    && run.calls.savedTo.join() === 't-docx', JSON.stringify(run.calls.picked));

run = await makeRun({ answers: ['docx'], picks: [] });
await ctrlS(run);
check(results, 'that Save As cancelled writes nothing and leaves the document modified',
  run.calls.savedTo.length === 0 && run.calls.savedInPlace === 0 && run.calls.endSaves.join() === '1'
    && isModified(run), JSON.stringify(run.calls));

// Save As to an .odt.
run = await makeRun({ name: 'Report.docx', answers: ['anyway', 'anyway'],
  picks: [{ token: 't-a', name: 'Minutes.odt' }, { token: 't-b', name: 'Minutes.odt' }] });
await saveAs(run);
check(results, 'Save As to an .odt asks, and ODT anyway writes it',
  run.calls.warnings.length === 1 && run.calls.savedTo.join() === 't-a', JSON.stringify(run.calls));
await saveAs(run);
check(results, 'every Save As to an .odt asks', run.calls.warnings.length === 2, String(run.calls.warnings.length));

run = await makeRun({ name: 'Report.docx', answers: ['anyway'], picks: [{ token: 't-a', name: 'Minutes.odt' }] });
await saveAs(run);
// The backend's current file follows the Save As.
run.open.name = 'Minutes.odt';
await ctrlS(run);
check(results, 'after ODT anyway in Save As, Ctrl+S of that document does not ask',
  run.calls.warnings.length === 1 && run.calls.savedInPlace === 1, JSON.stringify(run.calls));

run = await makeRun({ name: 'Report.docx', answers: ['docx'],
  picks: [{ token: 't-odt', name: 'Minutes.odt' }, { token: 't-docx', name: 'Minutes.docx' }] });
await saveAs(run);
picked = run.calls.picked[1] || {};
check(results, 'DOCX in Save As asks again for DOCX, starting on the file just chosen',
  run.calls.picked.length === 2 && picked.requestedExt === 'docx' && picked.startToken === 't-odt'
    && JSON.stringify(picked.filters) === JSON.stringify([{ name: 'DOCX', extensions: ['docx'] }]),
  JSON.stringify(run.calls.picked));
check(results, '... and writes the DOCX only', run.calls.savedTo.join() === 't-docx', run.calls.savedTo.join());

// The same from Save As: an .odt chosen again after DOCX asks again.
run = await makeRun({ name: 'Report.docx', answers: ['docx', 'anyway'],
  picks: [{ token: 't-odt', name: 'Minutes.odt' }, { token: 't-odt2', name: 'Minutes.odt' }] });
await saveAs(run);
check(results, 'Save As: an .odt chosen again after DOCX asks again',
  run.calls.warnings.length === 2, String(run.calls.warnings.length));
check(results, '... and ODT anyway there writes it', run.calls.savedTo.join() === 't-odt2',
  JSON.stringify(run.calls));

run = await makeRun({ name: 'Report.docx', answers: ['docx', 'cancel'],
  picks: [{ token: 't-odt', name: 'Minutes.odt' }, { token: 't-odt2', name: 'Minutes.odt' }] });
await saveAs(run);
check(results, '... Cancel there writes nothing and leaves the document modified',
  run.calls.warnings.length === 2 && run.calls.savedTo.length === 0 && run.calls.endSaves.join() === '1'
    && isModified(run), JSON.stringify(run.calls));

run = await makeRun({ name: 'Report.docx', answers: ['cancel'], picks: [{ token: 't-odt', name: 'Minutes.odt' }] });
await saveAs(run);
check(results, 'Cancel in Save As writes nothing and leaves the document modified',
  run.calls.savedTo.length === 0 && run.calls.endSaves.join() === '1' && isModified(run),
  JSON.stringify(run.calls));

run = await makeRun({ name: null, answers: ['anyway'], picks: [{ token: 't-new', name: 'Untitled.odt' }] });
await saveAs(run, DOCX);
check(results, 'the first save of a new document as .odt asks too',
  run.calls.warnings.length === 1 && run.calls.savedTo.join() === 't-new', JSON.stringify(run.calls));

// Formats that keep their layout do not ask.
for (const [name, pick] of [['Report.docx', 'Report.docx'], ['Book.ods', 'Book.ods'], ['Deck.odp', 'Deck.odp']]) {
  run = await makeRun({ name });
  await ctrlS(run);
  check(results, `Ctrl+S of ${name} does not ask`,
    run.calls.warnings.length === 0 && run.calls.savedInPlace === 1, JSON.stringify(run.calls));
  run = await makeRun({ name: 'Report.docx', picks: [{ token: 't', name: pick }] });
  await saveAs(run);
  check(results, `Save As to ${pick} does not ask`,
    run.calls.warnings.length === 0 && run.calls.savedTo.join() === 't', JSON.stringify(run.calls));
}

run = await makeRun({ name: 'REPORT.ODT', answers: ['anyway'] });
await ctrlS(run);
check(results, 'the extension is matched in any case', run.calls.warnings.length === 1,
  String(run.calls.warnings.length));

finish(results);
