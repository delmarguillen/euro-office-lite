// Checks that the bridge marks the editor of a spreadsheet converted from ODF
// before it hands it the document: sdkjs reads the columns of such a workbook
// by that mark (patches/sdkjs/0008-ods-column-without-style-default-width.patch).
//
// Run: node scripts/test-bridge-odf-source.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];

// The mark the editor has when the document reaches it.
async function markAtOpen(docType, fileName, options) {
  const bridge = await loadBridge();
  const seen = [];
  const editor = { openDocument() { seen.push(editor.eoOdfSource); } };
  bridge.sandbox.AscDesktopEditor._currentDocType = docType;
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor },
    AscCommon: { OpenFileResult: function() {}, History: {} },
  };
  bridge.sandbox.__options = options || null;
  bridge.run(`_loadEditorBin('AAAA', ${JSON.stringify(fileName)}, __options)`);
  bridge.stopTimers();
  return seen.length === 1 ? seen[0] : 'opened ' + seen.length + ' times; ' + bridge.logs.join(' | ');
}

for (const name of ['cells.ods', 'CELLS.ODS', 'template.ots', 'flat.fods']) {
  check(results, `${name}: marked as converted from ODF`, await markAtOpen('cell', name) === true);
}
for (const name of ['cells.xlsx', 'cells.xls', 'cells.csv', 'ods.xlsx']) {
  check(results, `${name}: not marked`, await markAtOpen('cell', name) === false);
}
check(results, 'a text document in ODF is not marked', await markAtOpen('word', 'text.odt') === false);
check(results, 'the name of a recovered document decides, not its path',
  await markAtOpen('cell', null, { name: 'cells.ods', skipRecovery: true }) === true);

finish(results);
