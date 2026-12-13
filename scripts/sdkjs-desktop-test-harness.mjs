// The app around the desktop editor, for the scripts/test-sdkjs-*.mjs checks
// that save a document: what window.AscDesktopEditor of src/bridge.js answers
// and keeps, and the Save as and Export of src/editor-patches.js. It runs in
// the vm of an editor opened with desktop: true (sdkjs-cell-test-harness.mjs,
// sdkjs-word-test-harness.mjs), where api is the editor.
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
  // What the bridge keeps of the document: a close asks when isModified is set
  // (its _isModified), and unsavedChanges is its _eoUnsavedChanges.
  var app = { isModified: false, unsavedChanges: false, exportRequested: false };

  window.AscDesktopEditor = {
    _currentDocType: '${docType}',
    LocalFileSaveChanges: function (changes, deleteIndex, count) { recovery.push(deleteIndex + '/' + count); },
    LocalFileSave: function (param) {
      saves.push({ saveAs: param.indexOf('saveas=true') !== -1, asCopy: app.exportRequested, wasModified: app.unsavedChanges });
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
    return { asked: AscCommon.History.Have_Changes(undefined, true), closeAsks: app.isModified };
  }

  // The two ways LocalFileSave of the bridge ends a save. The document stays
  // where it was after a save that fails, a Save as that is cancelled and an
  // Export: any code but 0 puts back the saved point, and 1 shows no error.
  function endSaveWritten() {
    app.unsavedChanges = false;
    window.DesktopOfflineAppDocumentEndSave(0);
  }
  function endSaveKeepingModified() {
    var wasModified = saves[saves.length - 1].wasModified;
    window.DesktopOfflineAppDocumentEndSave(1);
    if (!wasModified) return;
    app.unsavedChanges = true;
    app.isModified = true;
  }
  // Asks the editor for a save and ends the one it asks the app for. An editor
  // that sees nothing to save asks for none.
  function saveAndEnd(ask, end) {
    var asked = saves.length;
    ask();
    if (saves.length === asked) return;
    end();
  }
  function ctrlS() { api.asc_Save(); }
  // The panel of formats of Save as and the one of Export call asc_DownloadAs;
  // an Export marks its options isSaveAs.
  function askSaveAs() { api.asc_DownloadAs({ isSaveAs: false }); }
  function askExport() { api.asc_DownloadAs({ isSaveAs: true }); }

  function save() { saveAndEnd(ctrlS, endSaveWritten); }
  function failedSave() { saveAndEnd(ctrlS, endSaveKeepingModified); }
  function saveAs() { saveAndEnd(askSaveAs, endSaveWritten); }
  function cancelledSaveAs() { saveAndEnd(askSaveAs, endSaveKeepingModified); }
  function exportCopy() { saveAndEnd(askExport, endSaveKeepingModified); }
  // How many times the editor asked the app to write the file.
  function savesAsked() { return saves.length; }
`;
}

// Puts the app around the editor run runs code in.
export function installDesktopApp(run, docType) {
  run(desktopApp(docType));
  run('(function (win, api) {\n' + downloadAsOverride() + '\n})(window, api)');
}

export const CHANGED = { asked: true, closeAsks: true };
export const UNCHANGED = { asked: false, closeAsks: false };
