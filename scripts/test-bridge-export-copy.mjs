// Checks what File > Export does in the bridge: the editor calls LocalFileSave
// from within asc_DownloadAs, and editor-patches.js wraps that call in
// _eoRequestExport. The bridge then
// - tells save_file_as it is a copy (copy: true), whatever the format;
// - leaves the window's document as it was: not saved for recovery, its name
//   and modified mark unchanged, modified or not;
// while a Save As (no request) sends copy: false and moves the document, and a
// save that starts after the request has ended is never taken for an Export.
//
// Run: node scripts/test-bridge-export-copy.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];
const DOCX = 65;
const ODS = 259;
const PDF = 513;

// One save. `exported`: made inside _eoRequestExport, as the Export panel does.
// `modified`: whether the document had unsaved changes.
async function save({ fileType, picked, exported, modified, answer = 'ok', current = 'report.docx' }) {
  const calls = { saveAs: [], recoverySaved: 0, modifiedSent: [], titles: [], picked: [] };
  const bridge = await loadBridge({
    invoke: {
      write_editor_bin: () => 'ok',
      current_document: () => ({ token: 't-open', name: current }),
      pick_save_target: (args) => { calls.picked.push(args); return { token: 't-save', name: picked }; },
      save_file_as: (args) => { calls.saveAs.push(args); return args.copy ? 'copy' : answer; },
      recovery_mark_saved: () => { calls.recoverySaved += 1; return null; },
      set_window_title: (args) => { calls.titles.push(args.name); return null; },
      set_document_modified: (args) => { calls.modifiedSent.push(args.modified); return null; },
    },
  });
  bridge.sandbox.__TAURI__.dialog = { message: () => Promise.resolve() };
  bridge.sandbox.AscDesktopEditor._currentDocType = 'word';
  // sdkjs as asc_Save leaves it (word/Local/api.js): the saved point moved to
  // the current one, and EndSave with any code but 0 puts back the one before.
  const history = { index: 5, savedIndex: 5, lastSavedIndex: modified ? 2 : 5 };
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave(error) {
      if (error !== 0) history.savedIndex = history.lastSavedIndex;
      bridge.sandbox.AscDesktopEditor.onDocumentModifiedChanged(history.index !== history.savedIndex);
    },
  };
  bridge.sandbox.AscDesktopEditor._isModified = modified;
  if (modified) bridge.run('_eoMarkUnsavedChanges()');
  const call = `AscDesktopEditor.LocalFileSave('saveas=true;', '', null, ${fileType}, '{}')`;
  const saving = exported
    ? bridge.run(`(function() { var done; _eoRequestExport(function() { done = ${call}; }); return done; })()`)
    : bridge.run(call);
  await saving;
  bridge.stopTimers();
  calls.isModified = bridge.sandbox.AscDesktopEditor._isModified === true;
  calls.requestLeft = bridge.run('_eoExportRequested');
  return calls;
}

let calls = await save({ fileType: ODS, picked: 'report.ods', exported: true, modified: true });
check(results, 'an Export asks save_file_as for a copy', calls.saveAs.length === 1 && calls.saveAs[0].copy === true,
  JSON.stringify(calls.saveAs));
check(results, '... with the format of the panel as the dialog\'s only filter',
  calls.picked.length === 1 && calls.picked[0].requestedExt === 'ods', JSON.stringify(calls.picked));
check(results, '... does not count as a save for recovery', calls.recoverySaved === 0, String(calls.recoverySaved));
check(results, '... leaves the title on the document', calls.titles.length === 0, calls.titles.join());
check(results, '... and a modified document modified', calls.isModified, calls.modifiedSent.join());
check(results, 'the request ends with the call', calls.requestLeft === false, String(calls.requestLeft));

calls = await save({ fileType: ODS, picked: 'report.ods', exported: true, modified: false });
check(results, 'an Export of a document with no changes leaves it without the modified mark',
  !calls.isModified && !calls.modifiedSent.includes(true), calls.modifiedSent.join());

calls = await save({ fileType: DOCX, picked: 'report.docx', exported: true, modified: true });
check(results, 'an Export in the document\'s own format is a copy too',
  calls.saveAs[0].copy === true && calls.recoverySaved === 0 && calls.isModified, JSON.stringify(calls.saveAs));

calls = await save({ fileType: PDF, picked: 'report.pdf', exported: true, modified: false });
check(results, 'an Export to PDF is a copy', calls.saveAs[0].copy === true, JSON.stringify(calls.saveAs));
check(results, '... and leaves a document with no changes without the mark', !calls.isModified, calls.modifiedSent.join());

calls = await save({ fileType: ODS, picked: 'report.ods', exported: false, modified: true });
check(results, 'a Save As asks for no copy', calls.saveAs.length === 1 && calls.saveAs[0].copy === false,
  JSON.stringify(calls.saveAs));
check(results, '... marks the session saved and the document saved',
  calls.recoverySaved === 1 && !calls.isModified, `${calls.recoverySaved} ${calls.modifiedSent.join()}`);
check(results, '... and shows the new name', calls.titles.includes('report.ods'), calls.titles.join());

calls = await save({ fileType: DOCX, picked: 'report.pdf', exported: false, modified: true });
check(results, 'a PDF name typed in Save As is a copy', calls.saveAs[0].copy === true && calls.isModified,
  JSON.stringify(calls.saveAs));

// A save the editor starts later, outside the call _eoRequestExport made.
const bridge = await loadBridge();
let later = null;
bridge.sandbox.__later = (fn) => { later = fn; };
bridge.run('_eoRequestExport(function() { __later(function() { return _eoExportRequested; }); })');
check(results, 'a save started after the Export call is not an Export', later && later() === false);
bridge.run('try { _eoRequestExport(function() { throw new Error("editor"); }); } catch (e) {}');
check(results, 'an editor that throws does not leave the request on', bridge.run('_eoExportRequested') === false);
bridge.stopTimers();

finish(results);
