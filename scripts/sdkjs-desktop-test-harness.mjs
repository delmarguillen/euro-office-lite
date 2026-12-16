// The app around the desktop editor, for the scripts/test-sdkjs-*.mjs checks
// that save a document: what window.AscDesktopEditor of src/bridge.js answers
// and keeps, and the Save as and Export of src/editor-patches.js. It runs in
// the vm of an editor opened with desktop: true (sdkjs-cell-test-harness.mjs,
// sdkjs-word-test-harness.mjs), where api is the editor.
//
// Every request to write the file is counted: a save asks the app for one
// request of its kind, a save the editor refuses and the autosave for none.
// What differs is kept for takeSaveFaults(), which a check reads after its
// steps.
//
// The bridge writes the file after the editor has returned from its save, and
// the editor takes gestures and runs its autosave meanwhile: beginSave() leaves
// a Ctrl+S at that point, for the check to end it later.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const editorPatches = fileURLToPath(new URL('../src/editor-patches.js', import.meta.url));

// The asc_DownloadAs editor-patches.js puts on the editor, with the functions
// it calls: every Save as and Export goes through it.
export function downloadAsOverride() {
  const source = readFileSync(editorPatches, 'utf8').replace(/\r\n/g, '\n');
  const start = source.indexOf('                var origDownloadAs = api.asc_DownloadAs;');
  const end = source.indexOf("                if (typeof win.DesktopOfflineAppDocumentStartSave !== 'function') {", start);
  if (start < 0 || end < 0) throw new Error('editor-patches.js: cannot find the asc_DownloadAs override');
  return source.slice(start, end);
}

// docType is 'word', 'cell' or 'slide', as the bridge names the open editor.
function desktopApp(docType) {
  return `
  // The batches of the recovery session: "the index the session is cut at/the changes added".
  var recovery = [];
  // The saves the editor asked the app for.
  var saves = [];
  // What a check finds wrong in them: a request too many, one missing, one of
  // another kind, a save left running.
  var saveFaults = [];
  // Set while a check asks for a save: a request outside one has no user behind it.
  var userAsked = false;
  // A check that reads what was written sets it: the document as the bridge
  // takes it from the editor when the request arrives.
  var serializeDocument = null;
  // What the bridge keeps of the document: a close asks when isModified is set
  // (its _isModified), and unsavedChanges is its _eoUnsavedChanges.
  var app = { isModified: false, unsavedChanges: false, exportRequested: false };
  // As _eoBeginSave and _eoEndSave of the bridge: the saves of unsaved changes
  // still being written, which a close asks for too. One entry per request,
  // in order, says whether it counted.
  var savesPending = 0;
  var savesCounted = [];
  function beginPendingSave() {
    var counts = app.unsavedChanges;
    savesCounted.push(counts);
    if (counts) savesPending += 1;
  }
  function endPendingSave() {
    var counted = savesCounted.shift();
    if (counted) savesPending -= 1;
  }

  window.AscDesktopEditor = {
    _currentDocType: '${docType}',
    LocalFileSaveChanges: function (changes, deleteIndex, count) { recovery.push(deleteIndex + '/' + count); },
    LocalFileSave: function (param) {
      beginPendingSave();
      saves.push({
        saveAs: param.indexOf('saveas=true') !== -1,
        asCopy: app.exportRequested,
        wasModified: app.unsavedChanges,
        written: serializeDocument ? serializeDocument() : null,
      });
      if (userAsked) return;
      // The bridge writes the file all the same.
      saveFaults.push('the app was asked for a ' + kindOf(saves[saves.length - 1]) + ' no user asked for');
      endSaveWritten();
    },
    LocalFileGetOpenChangesCount: function () { return 0; },
    // The bridge answers true for a PDF only.
    LocalFileGetSaved: function () { return false; },
    LocalFileGetSourcePath: function () { return ''; },
    SetDocumentName: function () {},
    onDocumentModifiedChanged: function (isModified) {
      app.isModified = isModified;
      if (isModified) app.unsavedChanges = true;
    },
    OnSave: function () {},
  };
  // The notice of the bridge for a Save as or an Export refused in a review view.
  var reviewViewNotices = 0;
  window._eoTellSaveRefusedInReviewView = function () { reviewViewNotices += 1; };
  window._eoRequestExport = function (download) {
    app.exportRequested = true;
    try {
      download();
    } finally {
      app.exportRequested = false;
    }
  };
  // The bridge sets it once the document is open.
  AscCommon.History.UserSaveMode = true;
  api.isDocumentLoadComplete = true;

  // asked is the question the editor answers with onDocumentModifiedChanged,
  // closeAsks the answer the app has kept.
  function modified() {
    return { asked: AscCommon.History.Have_Changes(undefined, true), closeAsks: app.isModified || savesPending > 0 };
  }

  // The two ways LocalFileSave of the bridge ends a save. The document stays
  // where it was after a save that fails, a Save as that is cancelled and an
  // Export: any code but 0 puts back the saved point, and 1 shows no error.
  function endSaveWritten() {
    app.unsavedChanges = false;
    window.DesktopOfflineAppDocumentEndSave(0);
    endPendingSave();
  }
  function endSaveKeepingModified() {
    var wasModified = saves[saves.length - 1].wasModified;
    window.DesktopOfflineAppDocumentEndSave(1);
    if (wasModified) restoreModified();
    endPendingSave();
  }
  function restoreModified() {
    app.unsavedChanges = true;
    app.isModified = true;
  }
  // What each way of saving asks the app for, once. A save the editor refuses
  // asks for nothing.
  var IN_PLACE = { saveAs: false, asCopy: false };
  var SAVE_AS = { saveAs: true, asCopy: false };
  var COPY = { saveAs: true, asCopy: true };
  var NOTHING = null;
  function kindOf(request) {
    var kind = request.saveAs ? 'save as' : 'save in place';
    return request.asCopy ? kind + ' of a copy' : kind;
  }
  function ask(what) {
    userAsked = true;
    try {
      what();
    } finally {
      userAsked = false;
    }
  }
  // Asks the editor for a save, which must ask the app for the expected one
  // and no other. Answers how many it asked for.
  function askForSave(name, what, expected) {
    var asked = saves.length;
    ask(what);
    var made = saves.slice(asked).map(kindOf);
    var wanted = expected ? [kindOf(expected)] : [];
    if (made.join() !== wanted.join()) {
      saveFaults.push(name + ' asked the app for [' + made.join(', ') + '], expected [' + wanted.join(', ') + ']');
    }
    return made.length;
  }
  // Asks the editor for a save and ends each one it asks the app for, as the
  // bridge does. The editor must have no save running that it had not before.
  function saveAndEnd(name, what, expected, end) {
    var running = api.IsLongActionCurrent;
    var made = askForSave(name, what, expected);
    for (var ended = 0; ended < made; ++ended) end();
    if (api.IsLongActionCurrent !== running) saveFaults.push(name + ' left a save running');
  }
  function ctrlS() { api.asc_Save(); }
  // The panel of formats of Save as and the one of Export call asc_DownloadAs;
  // an Export marks its options isSaveAs.
  function askSaveAs() { api.asc_DownloadAs({ isSaveAs: false }); }
  function askExport() { api.asc_DownloadAs({ isSaveAs: true }); }

  function save() { saveAndEnd('Ctrl+S', ctrlS, IN_PLACE, endSaveWritten); }
  function failedSave() { saveAndEnd('Ctrl+S', ctrlS, IN_PLACE, endSaveKeepingModified); }
  function saveAs() { saveAndEnd('Save as', askSaveAs, SAVE_AS, endSaveWritten); }
  function cancelledSaveAs() { saveAndEnd('Save as', askSaveAs, SAVE_AS, endSaveKeepingModified); }
  function exportCopy() { saveAndEnd('Export', askExport, COPY, endSaveKeepingModified); }
  // The same gestures while the editor cannot save. The bridge would write
  // what an editor that does not refuse them asks for.
  function refusedSave() { saveAndEnd('Ctrl+S', ctrlS, NOTHING, endSaveWritten); }
  function refusedSaveAs() { saveAndEnd('Save as', askSaveAs, NOTHING, endSaveWritten); }
  function refusedExport() { saveAndEnd('Export', askExport, NOTHING, endSaveKeepingModified); }
  // A Ctrl+S with the file still being written when the next step comes, and
  // the two ways it ends. The steps between find the editor in that save.
  function beginSave() { askForSave('Ctrl+S', ctrlS, IN_PLACE); }
  function writeBegunSave() { endSaveWritten(); }
  function failBegunSave() { endSaveKeepingModified(); }
  // canSave is down while the editor hands its changes over, with no long
  // action under way: a gesture made then is refused by canSave alone.
  function whileCannotSave(gesture) {
    api.canSave = false;
    gesture();
    api.canSave = true;
  }
  // How many times the editor asked the app to write the file.
  function savesAsked() { return saves.length; }
  // The faults found since the last call.
  function takeSaveFaults() { return saveFaults.splice(0); }
  // What the last request wrote, when serializeDocument is set.
  function lastWritten() { return saves[saves.length - 1].written; }
`;
}

// Puts the app around the editor run runs code in.
export function installDesktopApp(run, docType) {
  run(desktopApp(docType));
  run('(function (win, api) {\n' + downloadAsOverride() + '\n})(window, api)');
}

export const CHANGED = { asked: true, closeAsks: true };
export const UNCHANGED = { asked: false, closeAsks: false };
// A save of unsaved changes being written: the editor counts its point as
// saved, and a close still asks until the file is written.
export const BEING_WRITTEN = { asked: false, closeAsks: true };

// The three ways to ask for a save, each with the step that expects the
// editor to refuse it.
export const REFUSED_GESTURES = [
  ['Ctrl+S', 'refusedSave'],
  ['Save as', 'refusedSaveAs'],
  ['Export', 'refusedExport'],
];
