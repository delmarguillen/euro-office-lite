// Checks how the bridge offers the format a new document was created in
// (unsaved_document_extension, new_document_format.rs):
// - its first Ctrl+S offers that format: the only filter on Linux, the first
//   one elsewhere; with no answer, the doc type's default as before;
// - a document from a template is offered the template's name in that format;
// - the format Save As starts on in its panel (_eoProposedSaveFormat);
// - a new spreadsheet from the ODF blank, or from an ODF template, is read
//   like an ODF file (eoOdfSource), and recovery keeps where it came from.
//
// Run: node scripts/test-bridge-new-document-format.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];

// Ctrl+S on a document with no file: sdkjs sends no format (fileType 0).
async function firstSave({ docType, ext, platform = 'Linux x86_64', templateBase = null }) {
  const picked = [];
  const bridge = await loadBridge({
    platform,
    invoke: {
      write_editor_bin: () => 'ok',
      current_document: () => null,
      unsaved_document_extension: () => ext,
      pick_save_target: (args) => { picked.push(args); return null; },
      set_document_modified: () => null,
    },
  });
  bridge.sandbox.__TAURI__.dialog = { message: () => Promise.resolve() };
  bridge.sandbox.AscDesktopEditor._currentDocType = docType;
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave() {},
  };
  if (templateBase) bridge.run(`_eoTemplateBaseName = ${JSON.stringify(templateBase)}`);
  await bridge.run(`AscDesktopEditor.LocalFileSave('', '', null, 0, '{}')`);
  bridge.stopTimers();
  firstSave.logs = bridge.logs;
  return picked[0];
}

const extensions = (args) => args.filters.map((filter) => filter.extensions[0]).join(',');

for (const [docType, ext] of [['word', 'odt'], ['cell', 'ods'], ['slide', 'odp']]) {
  const args = await firstSave({ docType, ext });
  check(results, `Linux: a new ${docType} document in ODF offers only ${ext}`, extensions(args) === ext, extensions(args));
}
for (const [docType, ext] of [['word', 'docx'], ['cell', 'xlsx'], ['slide', 'pptx']]) {
  const args = await firstSave({ docType, ext });
  check(results, `Linux: a new ${docType} document in OOXML offers only ${ext}, as before`, extensions(args) === ext, extensions(args));
}

await firstSave({ docType: 'word', ext: 'odt' });
check(results, 'the log says which formats the dialog got',
  firstSave.logs.some((line) => line.includes('[SAVE] dialog filters=odt')), firstSave.logs.join(' | '));
await firstSave({ docType: 'word', ext: 'odt', platform: 'MacIntel' });
check(results, '... all of them where there are several',
  firstSave.logs.some((line) => line.includes('[SAVE] dialog filters=odt,docx,rtf,txt,dotx,pdf')), firstSave.logs.join(' | '));

let args = await firstSave({ docType: 'word', ext: 'odt', platform: 'Win32' });
check(results, 'Windows: a new document in ODF lists every format, ODT first',
  extensions(args) === 'odt,docx,rtf,txt,dotx,pdf', extensions(args));
args = await firstSave({ docType: 'word', ext: 'docx', platform: 'Win32' });
check(results, 'Windows: a new document in OOXML lists them in the order of before',
  extensions(args) === 'docx,odt,rtf,txt,dotx,pdf', extensions(args));
args = await firstSave({ docType: 'cell', ext: null, platform: 'MacIntel' });
check(results, 'macOS: no answer from the backend keeps the order of before',
  extensions(args) === 'xlsx,ods,csv,xltx,pdf', extensions(args));
args = await firstSave({ docType: 'cell', ext: null });
check(results, 'Linux: no answer from the backend offers the doc type\'s default', extensions(args) === 'xlsx', extensions(args));

args = await firstSave({ docType: 'word', ext: 'odt', templateBase: 'Letter' });
check(results, 'a document from a template is offered its name in ODF', args.suggestedName === 'Letter.odt',
  JSON.stringify(args));
args = await firstSave({ docType: 'word', ext: 'docx', templateBase: 'Letter' });
check(results, '... and in OOXML as before', args.suggestedName === 'Letter.docx', JSON.stringify(args));

// The tile Ctrl+Shift+S focuses in the Save As panel.
async function proposed(docType, current, ext = null) {
  const bridge = await loadBridge({
    invoke: {
      current_document: () => (current ? { token: 't', name: current } : null),
      unsaved_document_extension: () => ext,
    },
  });
  bridge.sandbox.AscDesktopEditor._currentDocType = docType;
  const format = await bridge.run('_eoProposedSaveFormat()');
  bridge.stopTimers();
  return format;
}
const tiles = [
  ['word', 'report.docx', null, 65], ['word', 'report.odt', null, 67], ['word', 'old.doc', null, 65],
  ['word', 'Letter.dotx', null, 76], ['word', 'notes.txt', null, 69], ['cell', 'data.csv', null, 260],
  ['cell', 'book.xlsm', null, 257], ['cell', null, 'ods', 259], ['slide', null, 'odp', 131],
  ['slide', null, 'pptx', 129], ['word', null, null, 65],
];
for (const [docType, current, ext, format] of tiles) {
  const got = await proposed(docType, current, ext);
  check(results, `Save As starts on ${format} for ${current || 'a new ' + docType + ' document (' + ext + ')'}`, got === format, String(got));
}

// What the editor gets and what recovery keeps when a new document opens.
async function openNew(docType, pending) {
  const begun = [];
  const bridge = await loadBridge({ invoke: { recovery_begin: (args) => { begun.push(args); return 'id'; } } });
  const seen = [];
  const editor = { openDocument() { seen.push(editor.eoOdfSource); } };
  bridge.sandbox.AscDesktopEditor._currentDocType = docType;
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor },
    AscCommon: { OpenFileResult: function() {}, History: {} },
  };
  bridge.sandbox.__options = pending;
  bridge.run('_loadEditorBin("AAAA", null, __options)');
  await new Promise((resolve) => setTimeout(resolve, 0));
  bridge.stopTimers();
  return { mark: seen[0], begun: begun[0] };
}

let opened = await openNew('cell', { name: 'New spreadsheet', sourceName: 'blank.ods' });
check(results, 'a new spreadsheet from the ODF blank is read as ODF', opened.mark === true, String(opened.mark));
check(results, '... and recovery keeps its source', opened.begun && opened.begun.source === 'blank.ods', JSON.stringify(opened.begun));
opened = await openNew('cell', { name: 'New spreadsheet', sourceName: 'blank.xlsx' });
check(results, 'one from the OOXML blank is not', opened.mark === false, String(opened.mark));
opened = await openNew('cell', { name: 'New spreadsheet', sourceName: 'Budget.ots' });
check(results, 'one from an ODF template is read as ODF', opened.mark === true, String(opened.mark));
opened = await openNew('cell', { name: 'New spreadsheet', sourceName: 'blank.ods', skipRecovery: true, recovery: null });
check(results, 'a recovered one is read by the source recovery kept', opened.mark === true, String(opened.mark));

// A new spreadsheet in ODF recovered after a crash: the editor gets it as
// recovery hands it over (no file, its source), and the first Ctrl+S offers
// what the backend says it was created for (unsaved_document_extension,
// restored from the recovery folder), or the default of before when the
// folder kept nothing.
async function recoveredThenSaved(ext) {
  const picked = [];
  const bridge = await loadBridge({
    invoke: {
      write_editor_bin: () => 'ok',
      current_document: () => null,
      unsaved_document_extension: () => ext,
      pick_save_target: (args) => { picked.push(args); return null; },
      set_document_modified: () => null,
    },
  });
  bridge.sandbox.__TAURI__.dialog = { message: () => Promise.resolve() };
  const seen = [];
  const editor = { openDocument() { seen.push(editor.eoOdfSource); }, asc_nativeGetFile: () => 'bin' };
  bridge.sandbox.AscDesktopEditor._currentDocType = 'cell';
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor },
    AscCommon: { OpenFileResult: function() {}, History: {} },
    DesktopOfflineAppDocumentEndSave() {},
  };
  bridge.sandbox.__options = { name: 'New spreadsheet', sourceName: 'blank.ods', skipRecovery: true };
  bridge.run('_loadEditorBin("AAAA", null, __options)');
  await bridge.run(`AscDesktopEditor.LocalFileSave('', '', null, 0, '{}')`);
  const tile = await bridge.run('_eoProposedSaveFormat()');
  bridge.stopTimers();
  return { mark: seen[0], filters: picked[0] ? extensions(picked[0]) : null, tile };
}

let recovered = await recoveredThenSaved('ods');
check(results, 'a recovered new ODS is read as ODF', recovered.mark === true, String(recovered.mark));
check(results, '... its first Ctrl+S offers ODS', recovered.filters === 'ods', String(recovered.filters));
check(results, '... and Save As starts on ODS', recovered.tile === 259, String(recovered.tile));
recovered = await recoveredThenSaved(null);
check(results, 'a recovered folder that kept no format offers XLSX, as before', recovered.filters === 'xlsx' && recovered.tile === 257,
  `${recovered.filters} ${recovered.tile}`);

finish(results);
