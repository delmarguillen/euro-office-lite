// Checks the asc_DownloadAs of editor-patches.js that every Save As and
// Export goes through:
// - an Export (options.isSaveAs, the panel web-apps calls Save Copy as) reaches
//   LocalFileSave inside _eoRequestExport, and a Save As outside it;
// - in the spreadsheet and presentation editors, which enter the desktop save
//   without asc_Save, the saved point asc_Save would keep is kept, so the
//   EndSave(1) that ends an Export puts back the same point: a document with no
//   changes is not marked modified by an Export.
//
// Run: node scripts/test-bridge-export-saved-index.mjs [path/to/bridge.js]
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { check, finish, loadBridge, projectRoot } from './bridge-test-harness.mjs';

const results = [];
const source = (await readFile(path.join(projectRoot, 'src/editor-patches.js'), 'utf8')).replace(/\r\n/g, '\n');

// The override and the functions it calls, as editor-patches.js installs them.
function overrideBlock() {
  const start = source.indexOf('                var origDownloadAs = api.asc_DownloadAs;');
  const end = source.indexOf('                if (typeof win.DesktopOfflineAppDocumentStartSave !== \'function\') {', start);
  if (start < 0 || end < 0) throw new Error('editor-patches.js: cannot find the asc_DownloadAs override');
  return source.slice(start, end);
}

async function download(docType, options, userSavedIndex) {
  const bridge = await loadBridge();
  const seen = [];
  const win = {
    AscDesktopEditor: { _currentDocType: docType },
    AscCommon: { History: { UserSavedIndex: userSavedIndex } },
    DesktopOfflineAppDocumentStartSave(isSaveAs, password, force, docinfo, opts) {
      seen.push({ how: 'start', exporting: bridge.run('_eoExportRequested'), kept: api.LastUserSavedIndex, fileType: opts && opts.fileType });
    },
  };
  const api = {
    asc_DownloadAs() { seen.push({ how: 'natural' }); },
    asc_closeCellEditor() {},
    asc_Save(noUser, isSaveAs, attack, opts) {
      seen.push({ how: 'asc_Save', exporting: bridge.run('_eoExportRequested'), fileType: opts && opts.fileType });
    },
  };
  bridge.sandbox.__win = win;
  bridge.sandbox.__api = api;
  bridge.run('(function(win, api) {\n' + overrideBlock() + '\n})(__win, __api)');
  api.asc_DownloadAs(options);
  bridge.stopTimers();
  return { seen, api };
}

const exportOptions = { fileType: 259, isSaveAs: true };
const saveAsOptions = { fileType: 259, isSaveAs: false };

for (const docType of ['cell', 'slide']) {
  let run = await download(docType, exportOptions, null);
  check(results, `${docType}: an Export enters the desktop save inside the request`,
    run.seen.length === 1 && run.seen[0].how === 'start' && run.seen[0].exporting === true, JSON.stringify(run.seen));
  check(results, `${docType}: ... keeping the saved point of a document never saved (null, not undefined)`,
    run.seen[0].kept === null, String(run.seen[0].kept));
  run = await download(docType, exportOptions, 7);
  check(results, `${docType}: ... and of one saved before`, run.seen[0].kept === 7, String(run.seen[0].kept));
  run = await download(docType, saveAsOptions, 3);
  check(results, `${docType}: a Save As is outside the request`,
    run.seen.length === 1 && run.seen[0].exporting === false && run.seen[0].fileType === 259, JSON.stringify(run.seen));
}

let run = await download('word', exportOptions, null);
check(results, 'word: an Export goes through asc_Save inside the request',
  run.seen.length === 1 && run.seen[0].how === 'asc_Save' && run.seen[0].exporting === true, JSON.stringify(run.seen));
run = await download('word', undefined, null);
check(results, 'word: a Save As with no options is outside the request',
  run.seen.length === 1 && run.seen[0].exporting === false, JSON.stringify(run.seen));
run = await download('word', { fileType: 65, isNaturalDownload: true }, null);
check(results, 'a natural download still goes to the editor\'s own', run.seen[0].how === 'natural', JSON.stringify(run.seen));

finish(results);
