// Paste with just the first destination cell selected. The sheet can show
// the new text even though the table still has the old names. Opening the
// saved workbook and rendering a PDF both use those names for the headers.
//
// With the sdkjs patches applied:
//   node scripts/test-sdkjs-pasted-table-headers.mjs [path/to/sdkjs]
import { openCellEditor } from './sdkjs-cell-test-harness.mjs';
import { installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { makeReport } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const { same, finish } = makeReport();

const template = openCellEditor({ sdkjsRoot });
const data = template(`
  function row(index, values) {
    values.forEach(function (value, col) {
      ws().getCell3(index, col).setValue(value);
    });
  }
  row(0, ['Label', 'Column1', 'Column2', 'Column3']);
  row(1, ['Data', '1', '2', '3']);
  // Formulas are pasted in a second pass. A header takes the calculated text.
  row(4, ['New', 'City', 'Item', '="Cost"']);
  row(5, ['New', 'City', 'Item', 'Cost']);
  ws().autoFilters.addAutoFilter('TableStyleLight1', new Asc.Range(1, 0, 3, 1), true);
  api.asc_nativeGetFile();
`);

const headers = `[
  [0, 1, 2, 3].map(function (col) { return ws().getCell3(0, col).getValueWithFormat(); }),
  ws().TableParts[0].TableColumns.map(function (column) { return column.Name; })
]`;
const before = [['Label', 'Column1', 'Column2', 'Column3'], ['Column1', 'Column2', 'Column3']];

function checkPaste(label, paste, expected) {
  const run = openCellEditor({ sdkjsRoot, data, desktop: true });
  installDesktopApp(run, 'cell');
  run(`
    window.AscDesktopEditor.IsLocalFile = function () { return true; };
    // The clipboard checks for a selection inside a shape. No drawing canvas in the vm.
    var controller = new AscFormat.DrawingObjectsController(view().objectRender);
    controller.updateOverlay = function () {};
    controller.updateSelectionState = function () {};
    view().objectRender.controller = controller;
    serializeDocument = function () { return api.asc_nativeGetFile(); };
    function select(ref) {
      var range = ws().getRange2(ref).bbox;
      ws().selectionRange.ranges = [range.clone()];
      ws().selectionRange.setActiveCell(range.r1, range.c1);
    }
  `);
  same(label + ' before paste', run(headers), before);
  paste(run);
  same(label + ' cells and table names', run(headers), expected);
  for (const action of ['saveAs', 'exportCopy']) {
    run(action + '()');
    same(label + ' ' + action + ' requests', run('takeSaveFaults()'), []);
    const reopen = openCellEditor({ sdkjsRoot, data: run('lastWritten()') });
    same(label + ' ' + action + ' reopened', reopen(headers), expected);
  }
  run('api.asc_Undo()');
  same(label + ' undo', run(headers), before);
  run('api.asc_Redo()');
  same(label + ' redo', run(headers), expected);
}

checkPaste('Text starting in the table', function (run) {
  run(`
    select('B1');
    api.asc_PasteData(AscCommon.c_oAscClipboardDataFormat.Text, 'City\\tItem\\tCost');
  `);
}, [['Label', 'City', 'Item', 'Cost'], ['City', 'Item', 'Cost']]);

// Copy the same row from outside the table with just A1 selected. Only the
// formula needs recalculation before the table reads D1 and replaces it with text.
function checkInternalCopy(label, row, isFormula) {
  checkPaste(label, function (run) {
    const source = run(`
      var cell = ws().getRange2('D${row}');
      [cell.isFormula(), cell.getValueWithFormat()]
    `);
    same(label + ' source', source, [isFormula, 'Cost']);
    run(`
      select('A${row}:D${row}');
      var copy = AscCommonExcel.g_clipboardExcel.copyProcessor.getBinaryForCopy(ws(), view().objectRender);
      select('A1');
      api.asc_PasteData(AscCommon.c_oAscClipboardDataFormat.Internal, copy);
    `);
  }, [['New', 'City', 'Item', 'Cost'], ['City', 'Item', 'Cost']]);
}

checkInternalCopy('Internal copy of literal Cost', 6, false);
checkInternalCopy('Internal copy of formula ="Cost"', 5, true);

finish();
