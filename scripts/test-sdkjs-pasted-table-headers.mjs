// Paste with just the first destination cell selected. The sheet can show
// the new text even though the table still has the old names. Opening the
// saved workbook and rendering a PDF both use those names for the headers.
//
// With the sdkjs patches applied:
//   node scripts/test-sdkjs-pasted-table-headers.mjs [path/to/sdkjs]
import { openCellEditor } from './sdkjs-cell-test-harness.mjs';
import { installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { makeReport } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv.slice(2).find(arg => arg !== '--formula-goals');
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

function openDesktop(data) {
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
      var refs = Array.isArray(ref) ? ref : [ref];
      ws().selectionRange.ranges = refs.map(function (r) { return ws().getRange2(r).bbox.clone(); });
      var range = ws().selectionRange.getLast();
      ws().selectionRange.setActiveCell(range.r1, range.c1);
    }
    function copyTo(ref, dest, mode, skip) {
      select(ref);
      var clip = AscCommonExcel.g_clipboardExcel.copyProcessor.getBinaryForCopy(ws(), view().objectRender);
      select(dest);
      if (!mode) {
        api.asc_PasteData(AscCommon.c_oAscClipboardDataFormat.Internal, clip);
        return;
      }
      var props = new Asc.SpecialPasteProps();
      props.asc_setProps(Asc.c_oSpecialPasteProps[mode]);
      if (skip) props.asc_setSkipBlanks(true);
      // Supply the internal clipboard payload that the special paste dialog would read.
      var input = AscCommon.g_specialPasteHelper.specialPasteData;
      input._format = AscCommon.c_oAscClipboardDataFormat.Internal;
      input.data1 = clip;
      input.activeRange = ws().selectionRange.clone(ws());
      api.wb.specialPasteData(props, true);
    }
  `);
  return run;
}

// Opening a file can repair the cells from the column names. Check the raw
// text and its type before saving as well as in a fresh editor.
const contents = `(function () {
  var table = ws().TableParts[0];
  return table.TableColumns.map(function (column, index) {
    var cell = ws().getCell3(0, index + 1);
    return [cell.getValueData().value.text, cell.isFormula(),
      cell.getType() === AscCommon.CellValueType.String, column.Name];
  });
})()`;

function checkHeaders(label, run, names, display) {
  same(label, run(contents), names.map(name => [name, false, true, name]));
  same(label + ' B1 display', run("ws().getRange2('B1').getValueWithFormat()"), display || names[0]);
}

function checkPaste(label, paste, expected) {
  const run = openDesktop(data);
  same(label + ' before paste', run(headers), before);
  paste(run);
  checkHeaders(label, run, expected[1]);
  same(label + ' cells and table names', run(headers), expected);
  for (const action of ['saveAs', 'exportCopy']) {
    run(action + '()');
    same(label + ' ' + action + ' requests', run('takeSaveFaults()'), []);
    const reopen = openCellEditor({ sdkjsRoot, data: run('lastWritten()') });
    same(label + ' ' + action + ' reopened', reopen(headers), expected);
    checkHeaders(label + ' ' + action + ' reopened', reopen, expected[1]);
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

// Copy the same row from outside the table with just A1 selected.
function checkInternalCopy(label, row, isFormula) {
  const names = ['City', 'Item', 'Cost'];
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
  }, [['New', 'City', 'Item', 'Cost'], names]);
}

checkInternalCopy('Internal copy of literal Cost', 6, false);
checkInternalCopy('Internal copy of formula ="Cost"', 5, true);

const fixture = openCellEditor({ sdkjsRoot });
const general = fixture(`
  function row(index, values) {
    values.forEach(function (value, col) { ws().getCell3(index, col).setValue(value); });
  }
  row(0, ['Old', 'Cost', 'Unit', 'Rate', '=A1&"!"']);
  row(1, ['Data', '1', '2', '3', 'Dest']);
  row(4, ['New', '=$E$1']);
  row(5, ['Src', '=E7&"!"']);
  ws().getRange2('E7').setValue('Source');
  row(7, ['Other', 'Target', 'Final']);
  row(8, ['Next', '', 'Total']);
  ws().autoFilters.addAutoFilter('TableStyleLight1', new Asc.Range(1, 0, 3, 1), true);
  ws().getRange2('B8').setNumFormat('0;-0;0;"USD "@');
  ws().setColWidth(16, 0, 4);
  ws().getRange2('H8').setValue('Wide');
  ws().setColWidth(25, 7, 7);
  var comment = new Asc.asc_CCommentData(null);
  comment.asc_putText("Note");
  comment.bDocument = false;
  comment.asc_putCol(1);
  comment.asc_putRow(7);
  view().cellCommentator.addComment(comment, true);
  api.asc_nativeGetFile();
`);
const formatted = fixture(`
  ws().getRange2('B1').setNumFormat('0;-0;0;"USD "@');
  api.asc_nativeGetFile();
`);

function checkRoundTrip(label, run, names, display, precedent) {
  checkHeaders(label, run, names, display);
  if (precedent) checkPrecedent(label, run, precedent);
  run('saveAs()');
  same(label + ' save', run('takeSaveFaults()'), []);
  const reopened = openCellEditor({ sdkjsRoot, data: run('lastWritten()') });
  checkHeaders(label + ' reopened', reopened, names, display);
  if (precedent) {
    checkPrecedent(label + ' reopened', reopened, precedent);
    run('exportCopy()');
    same(label + ' export requests', run('takeSaveFaults()'), []);
    const exported = openCellEditor({ sdkjsRoot, data: run('lastWritten()') });
    checkHeaders(label + ' export', exported, names, display);
    checkPrecedent(label + ' export', exported, precedent);
  }
}

function checkEdit(label, paste, names, options = {}) {
  const run = openDesktop(options.formatted ? formatted : general);
  if (options.source) {
    const cell = "ws().getRange2('" + options.source + "')";
    same(label + ' source formula', run('[' + cell + '.isFormula(), ' + cell + '.getValueWithoutFormat()]'),
      [true, options.result]);
  }
  run(paste);
  // Even an invisible rename of a skipped cell would leave a history item.
  if (options.renames !== undefined) {
    const count = run(`
      var point = AscCommon.History.Points[AscCommon.History.Index];
      point ? point.Items.filter(function (item) {
        return item.Class === AscCommonExcel.g_oUndoRedoAutoFilters &&
          item.Type === AscCH.historyitem_AutoFilter_ChangeColumnName;
      }).length : 0
    `);
    same(label + ' renames', count, options.renames);
  }
  if (options.verify) options.verify(run);
  checkRoundTrip(label, run, names, options.display);
  run('api.asc_Undo()');
  checkRoundTrip(label + ' undo', run, ['Cost', 'Unit', 'Rate'], options.formatted ? 'USD Cost' : 'Cost');
  run('api.asc_Redo()');
  checkRoundTrip(label + ' redo', run, names, options.display);
}

// E1 depends on A1, which changes in the same paste as B1's reference to E1.
checkEdit('Changed precedent', "copyTo('A5:B5', 'A1')", ['New!', 'Unit', 'Rate'],
  { source: 'B5', result: 'Old!' });
// B6 references E7 and the pasted formula in B1 references E2.
checkEdit('Relative reference', "copyTo('A6:B6', 'A1')", ['Dest!', 'Unit', 'Rate'],
  { source: 'B6', result: 'Source!' });
checkEdit('Values only', "copyTo('A6:B6', 'A1', 'pasteOnlyValues')", ['Source!', 'Unit', 'Rate']);
checkEdit('Duplicate zeros', `
  select('B1');
  api.asc_PasteData(AscCommon.c_oAscClipboardDataFormat.Text, '0\\t0');
`, ['0', '02', 'Rate']);

const unchanged = ['Cost', 'Unit', 'Rate'];
const currency = { formatted: true, display: 'USD Cost' };
checkEdit('Format only', "copyTo('A8:C8', 'A1', 'pasteOnlyFormating')", unchanged, { display: 'USD Cost', renames: 0 });
checkEdit('Comments only', "copyTo('A8:C8', 'A1', 'comments')", unchanged, {
  ...currency, renames: 0,
  verify(run) {
    same('Comment copied to B1', run('view().cellCommentator.getComment(1, 0).asc_getText()'), 'Note');
  },
});
checkEdit('Width only', "copyTo('G8:I8', 'A1', 'columnWidth')", unchanged, {
  ...currency, renames: 0,
  verify(run) {
    same('Width of H copied to B', run('ws().getColWidth(1)'), run('ws().getColWidth(7)'));
  },
});
checkEdit('Skip blank B9', "copyTo('A9:C9', 'A1', 'paste', true)", ['Cost', 'Total', 'Rate'],
  { ...currency, renames: 1 });
checkEdit('Paste blank B9', "copyTo('A9:C9', 'A1', 'paste')", ['Column1', 'Total', 'Rate']);
checkEdit('Values into formatted header', "copyTo('A8:C8', 'A1', 'pasteOnlyValues')",
  ['Target', 'Final', 'Rate'], { formatted: true, display: 'USD Target' });

// E1 must stay live even when the SDK restores the original header on reopen.
function checkPrecedent(label, run, expected) {
  same(label + ' E1', run(`
    var e1 = ws().getRange2('E1');
    [e1.isFormula(), e1.getFormula(), e1.getValueWithoutFormat()]
  `), expected);
}

function checkDependentPaste(label, book, paste, beforeE1, afterE1) {
  const run = openDesktop(book);
  checkPrecedent(label + ' before', run, beforeE1);
  run(paste);
  const names = ['New', 'Column2', 'Column3'];
  checkRoundTrip(label, run, names, undefined, afterE1);
  run('api.asc_Undo()');
  checkRoundTrip(label + ' undo', run, before[1], undefined, beforeE1);
  run('api.asc_Redo()');
  checkRoundTrip(label + ' redo', run, names, undefined, afterE1);
}

const indirect = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('A1').setValue('Old');
  ws().getRange2('E1').setValue('=INDIRECT("A1")');
  ws().getRange2('B6').setValue('=$E$1');
  api.asc_nativeGetFile();
`);
checkDependentPaste('Volatile precedent', indirect, "copyTo('A6:B6', 'A1')",
  [true, 'INDIRECT("A1")', 'Old'], [true, 'INDIRECT("A1")', 'New']);

const multiple = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('E1').setValue('Old');
  ws().getRange2('H1').setValue('New');
  ws().getRange2('B5').setValue('=E5');
  api.asc_nativeGetFile();
`);
// B5 becomes =E1 in B1 and =H1 in E1, regardless of the selection order.
for (const refs of [['B1', 'E1'], ['E1', 'B1']]) {
  checkDependentPaste('Multiple destinations ' + refs, multiple,
    `copyTo('B5', ${JSON.stringify(refs)})`, [false, '', 'Old'], [true, 'H1', 'New']);
}

// Resolve both headers against the pasted formulas before either becomes text.
const dependent = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('F1').setValue('New');
  ws().getRange2('B5').setValue('=IF(ISNUMBER(D5),"N",LEN(D5))');
  ws().getRange2('B6').setValue('=LEN(F6)');
  ws().getRange2('D6').setValue('=IF(ISNUMBER(B6),"N",LEN(B6))');
  api.asc_nativeGetFile();
`);
const shared = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('E1').setValue('=RAND()');
  ws().getRange2('B5').setValue('=B$2&"-"&$E$1');
  ws().getRange2('B6').setValue('=$E$1');
  api.asc_nativeGetFile();
`);

function checkHeaderPair(label, run, expected) {
  same(label + ' visible', run("['B1','D1'].map(ref => ws().getRange2(ref).getValueWithFormat())"),
    [expected[0], expected[2]]);
  checkRoundTrip(label, run, expected);
  run('api.asc_Undo()');
  checkRoundTrip(label + ' undo', run, before[1]);
  run('api.asc_Redo()');
  checkRoundTrip(label + ' redo', run, expected);
}

// Count RAND evaluations independently of unrelated
// random numbers, and distinguish header reads from the closing calculation.
function pasteWithRand(label, source, refs, hasHeaders, book = shared, width = 1) {
  const run = openDesktop(book);
  run(`
    var dep = ws().workbook.dependencyFormulas;
    var count = 0, cycles = 0, samples = [];
    AscCommonExcel.cFormulaFunction.RAND.prototype.Calculate = function () {
      samples.push(cycles);
      return new AscCommonExcel.cNumber(++count / 100);
    };
    var calculate = dep._calculateDirty;
    dep._calculateDirty = function () {
      cycles++;
      return calculate.apply(this, arguments);
    };
    dep.calcTree(null, true);
  `);
  const closing = Array(width).fill(1);
  same(label + ' control', run('[cycles, samples.slice()]'), [1, closing]);
  run(`
    select('${source}');
    var clip = AscCommonExcel.g_clipboardExcel.copyProcessor.getBinaryForCopy(ws(), view().objectRender);
    select(${JSON.stringify(refs)});
    cycles = 0;
    samples = [];
    api.asc_PasteData(AscCommon.c_oAscClipboardDataFormat.Internal, clip);
  `);
  const expected = hasHeaders ? Array(width).fill(0).concat(closing) : closing;
  same(label + ' calculation', run('[cycles, samples.slice()]'), [1, expected]);
  same(label + ' closing value', run("ws().getRange2('E1').getValueWithoutFormat()"),
    String(((hasHeaders ? 2 : 1) * width + 1) / 100));
  return run;
}

for (const refs of [['B1', 'D1'], ['D1', 'B1']]) {
  const run = openDesktop(dependent);
  run(`copyTo('B5', ${JSON.stringify(refs)})`);
  checkHeaderPair('Dependent headers ' + refs, run, ['N', 'Column2', '3']);

  const label = 'Shared RAND ' + refs;
  const random = pasteWithRand(label, 'B5', refs, true);
  checkHeaderPair(label, random, ['1-0.02', 'Column2', '3-0.02']);
}

// RAND returns one sample per element. Reading G1 before E1 must not
// reuse the third element of the previous calculation (0.03).
const matrixBook = openCellEditor({ sdkjsRoot, data })(`
  var target = ws().getRange2('E1:G1');
  target.setValue('=RAND()', null, true, target.bbox);
  ws().getRange2('B5').setValue('=B$2&"-"&E$1');
  api.asc_nativeGetFile();
`);
for (const refs of [['B1', 'D1'], ['D1', 'B1']]) {
  const label = 'Shared array RAND ' + refs;
  const run = pasteWithRand(label, 'B5', refs, true, matrixBook, 3);
  checkHeaderPair(label, run, ['1-0.04', 'Column2', '3-0.06']);
}

const adjacent = openDesktop(dependent);
adjacent("copyTo('B6:D6', 'B1')");
checkHeaderPair('Dependent headers in one range', adjacent, ['3', 'Item', 'N']);

for (const refs of [['B2', 'D2'], ['F1', 'H1']]) {
  const label = 'Non-header formulas ' + refs;
  const run = pasteWithRand(label, 'B6', refs, false);
  same(label + ' results', run(`${JSON.stringify(refs)}.map(function (ref) {
    var cell = ws().getRange2(ref);
    return [cell.getFormula(), cell.getValueWithoutFormat()];
  })`), [['$E$1', '0.02'], ['$E$1', '0.02']]);
  checkHeaders(label, run, before[1]);
}

// A copied row can reuse a name that another pasted column releases.
// Actual duplicates are resolved left to right, including Ctrl selections.
const literals = openCellEditor({ sdkjsRoot, data })(`
  function setRow(index, values) {
    values.forEach((value, col) => ws().getCell3(index, col + 1).setValue(value));
  }
  setRow(6, ['Column3', 'Item', 'Four']);
  setRow(7, ['Column3', 'Item', 'Column1']);
  setRow(8, ['Name', 'Name', 'Name']);
  api.asc_nativeGetFile();
`);
function checkLiterals(source, destination, names) {
  const run = openDesktop(literals);
  run(`copyTo('${source}', ${JSON.stringify(destination)})`);
  checkHeaderPair('Literals ' + source + ' to ' + destination, run, names);
}
checkLiterals('B6:D6', 'B1', ['City', 'Item', 'Cost']);
checkLiterals('B6:D6', 'B1:D1', ['City', 'Item', 'Cost']);
checkLiterals('B7:D7', 'B1', ['Column3', 'Item', 'Four']);
checkLiterals('B8:D8', 'B1', ['Column3', 'Item', 'Column1']);
checkLiterals('B9:D9', 'B1', ['Name', 'Name2', 'Name3']);
for (const refs of [['B1', 'D1'], ['D1', 'B1']]) {
  checkLiterals('B9', refs, ['Name', 'Column2', 'Name2']);
  checkLiterals('B7', refs, ['Column3', 'Column2', 'Column32']);
}

// MATCH in D1 must not populate a lookup cache with temporary numeric
// headers. E1, outside the paste, must stay at zero through save and redo.
const lookup = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('E1').setValue('=IFERROR(MATCH(3,B1:C1,0),0)');
  ws().getRange2('B6').setValue('=3');
  ws().getRange2('C6').setValue('x');
  ws().getRange2('D6').setValue('=MATCH(3,B6:C6,0)');
  api.asc_nativeGetFile();
`);
const match = openDesktop(lookup);
const outside = [true, 'IFERROR(MATCH(3,B1:C1,0),0)', '0'];
checkPrecedent('MATCH before', match, outside);
match("copyTo('B6:D6', 'B1')");
for (const action of ['paste', 'undo', 'redo']) {
  if (action === 'undo') match('api.asc_Undo()');
  if (action === 'redo') match('api.asc_Redo()');
  const label = 'MATCH ' + action;
  const names = action === 'undo' ? before[1] : ['3', 'x', '1'];
  checkHeaders(label, match, names);
  checkPrecedent(label, match, outside);
  for (const op of ['saveAs', 'exportCopy']) {
    match(op + '()');
    same(label + ' ' + op, match('takeSaveFaults()'), []);
    const reopened = openCellEditor({ sdkjsRoot, data: match('lastWritten()') });
    checkHeaders(label + ' ' + op, reopened, names);
    checkPrecedent(label + ' ' + op, reopened, outside);
  }
}

// A formula can return a name currently held by another destination.
const reused = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('F1').setValue('abcd');
  ws().getRange2('B5').setValue('=IF(ISNUMBER(D5),"Column3",LEN(D5))');
  ws().getRange2('D5').setValue('7');
  api.asc_nativeGetFile();
`);
for (const refs of [['B1', 'D1'], ['D1', 'B1']]) {
  const run = openDesktop(reused);
  run(`copyTo('B5', ${JSON.stringify(refs)})`);
  checkHeaderPair('Reused formula name ' + refs, run, ['Column3', 'Column2', '4']);
}

// Check the physical column, not just the label. The two columns have
// different data and an existing structured reference to each of them.
const swapBook = openCellEditor({ sdkjsRoot })(`
  [['Name', 'A', 'B'], ['x', '1', 'p'], ['y', '2', 'q'], ['z', '3', 'r']].forEach((row, r) =>
    row.forEach((text, c) => ws().getCell3(r, c).setValue(text)));
  ws().autoFilters.addAutoFilter('TableStyleLight1', new Asc.Range(0, 0, 2, 3), true);
  ws().insertSlicer('A', ws().TableParts[0].DisplayName, AscCommonExcel.insertSlicerType.table);
  ws().getRange2('F1').setValue('=INDEX(Table1[A],1)');
  ws().getRange2('G1').setValue('=INDEX(Table1[B],1)');
  api.asc_nativeGetFile();
`);

function checkSavedState(label, run, check) {
  check(label, run);
  run('saveAs()');
  same(label + ' save', run('takeSaveFaults()'), []);
  check(label + ' reopened', openCellEditor({ sdkjsRoot, data: run('lastWritten()') }));
}

function checkSwap(label, run, swapped) {
  const first = swapped ? 'B' : 'A';
  const second = swapped ? 'A' : 'B';
  same(label, run(`
    var table = ws().TableParts[0], slicer = ws().aSlicers[0];
    var column = slicer.getTableSlicerCache().column;
    [table.TableColumns.map(c => c.Name), column, table.getTableIndexColumnByName(column),
      slicer.cacheDefinition.getFilterValues().values.map(v => v.text),
      ['F1','G1'].map(ref => [ws().getRange2(ref).getFormula(), ws().getRange2(ref).getValueWithoutFormat()])]
  `), [['Name', first, second], first, 1, ['1', '2', '3'],
    [['INDEX(Table1[' + first + '],1)', '1'], ['INDEX(Table1[' + second + '],1)', 'p']]]);
}

for (const selection of ['B1', 'B1:C1']) {
  const run = openDesktop(swapBook);
  const label = 'Slicer swap ' + selection;
  checkSwap(label + ' before', run, false);
  run(`select('${selection}'); api.asc_PasteData(AscCommon.c_oAscClipboardDataFormat.Text, 'B\\tA')`);
  for (const action of ['paste', 'undo', 'redo']) {
    if (action === 'undo') run('api.asc_Undo()');
    if (action === 'redo') run('api.asc_Redo()');
    checkSavedState(label + ' ' + action, run, (name, editor) => checkSwap(name, editor, action !== 'undo'));
  }
}

const generated = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('B1').setValue('Cost');
  ws().getRange2('C1').setValue('Unit');
  ws().getRange2('D1').setValue('Column1');
  ws().checkChangeTablesContent(ws().getRange2('B1:D1').bbox);
  ws().getRange2('B8').setValue('column1');
  ws().getRange2('D8').setValue('Rate');
  ws().getRange2('F1').setValue('=SUM(Table1[Column1])');
  api.asc_nativeGetFile();
`);
for (const selection of ['B1', 'B1:D1']) {
  const run = openDesktop(generated);
  run(`copyTo('B8:D8', '${selection}')`);
  for (const action of ['paste', 'undo', 'redo']) {
    if (action === 'undo') run('api.asc_Undo()');
    if (action === 'redo') run('api.asc_Redo()');
    const names = action === 'undo' ? ['Cost', 'Unit', 'Column1'] : ['column1', 'Column2', 'Rate'];
    checkSavedState('Generated name ' + selection + ' ' + action, run, (label, editor) => {
      checkHeaders(label, editor, names);
      same(label + ' original reference', editor(`
        var ref = ws().getRange2('F1');
        [ref.getFormula(), ref.getValueWithoutFormat()]
      `), ['SUM(Table1[' + names[2] + '])', '3']);
      if (label.endsWith(' reopened')) {
        same(label + ' new references', editor(`
          ws().TableParts[0].TableColumns.map(function (col, index) {
            var result = ws().getCell3(10, index);
            result.setValue('=SUM(Table1[' + col.Name + '])');
            return result.getValueWithoutFormat();
          })
        `), ['1', '2', '3']);
      }
    });
  }
}

const longName = 'x'.repeat(255);
const longBook = openCellEditor({ sdkjsRoot, data })(`
  ['B8', 'C8', 'D8'].forEach(ref => ws().getRange2(ref).setValue('${longName}'));
  api.asc_nativeGetFile();
`);
const longNames = [longName, longName.slice(0, 254) + '2', longName.slice(0, 254) + '3'];
for (const selection of ['B1', 'B1:D1']) {
  const run = openDesktop(longBook);
  run(`copyTo('B8:D8', '${selection}')`);
  checkHeaderPair('Long duplicates ' + selection, run, longNames);
  run('api.asc_Undo(); api.asc_Redo()');
  checkRoundTrip('Long duplicates second redo ' + selection, run, longNames);
}

// A merge extending beyond the target rejects the paste. No rename or
// undo entry should be created for the formatted header at its left.
const rejected = openCellEditor({ sdkjsRoot, data: formatted })(`
  ws().getRange2('D1').setNumFormat('0;-0;0;"USD "@');
  ws().getRange2('E1:F1').merge(Asc.c_oAscMergeOptions.Merge);
  api.asc_nativeGetFile();
`);
const refused = openDesktop(rejected);
const point = refused('AscCommon.History.Index');
refused(`
  var errors = [];
  api.wb.handlers.add('asc_onError', id => errors.push(id));
  copyTo('B8:C8', 'D1');
`);
same('Paste refused', refused('errors.includes(Asc.c_oAscError.ID.PastInMergeAreaError)'), true);
same('Rejected paste history', refused('AscCommon.History.Index'), point);
checkSavedState('Rejected paste', refused, (label, editor) => {
  checkHeaders(label, editor, unchanged, 'USD Cost');
  same(label + ' formatted text and merge', editor(`
    [ws().getRange2('D1').getValueWithFormat(), ws().getRange2('E1').hasMerged().getName()]
  `), ['USD Rate', 'E1:F1']);
});

// Data formulas must not restrict header updates to the initial selection.
const mixedBook = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('B7').setValue('X');
  ws().getRange2('C7').setValue('3');
  ws().getRange2('D7').setValue('=C7+2');
  api.asc_nativeGetFile();
`);
for (const selection of ['B1', 'B1:D2']) {
  const run = openDesktop(mixedBook);
  run(`copyTo('B6:D7', '${selection}')`);
  for (const action of ['paste', 'undo', 'redo']) {
    if (action === 'undo') run('api.asc_Undo()');
    if (action === 'redo') run('api.asc_Redo()');
    const undo = action === 'undo';
    const names = undo ? before[1] : ['City', 'Item', 'Cost'];
    checkSavedState('Mixed block ' + selection + ' ' + action, run, (label, editor) => {
      same(label, editor(contents), names.map(name => [name, false, true, name]));
      same(label + ' data', editor(`
        var cell = ws().getRange2('D2');
        [cell.getFormula(), cell.getValueWithoutFormat()]
      `), undo ? ['', '3'] : ['C2+2', '5']);
    });
  }
}

// The last selection is different in each order. Both tables must follow
// their own pasted cells, including the relative references in the data.
const pairBook = openCellEditor({ sdkjsRoot, data: mixedBook })(`
  [['East', 'West', 'North'], ['4', '5', '6']].forEach((row, r) =>
    row.forEach((val, c) => ws().getCell3(r, c + 6).setValue(val)));
  ws().autoFilters.addAutoFilter('TableStyleLight1', new Asc.Range(6, 0, 8, 1), true);
  ws().getRange2('K1').setValue('=SUM(Table1[Column2])');
  ws().getRange2('K2').setValue('=SUM(Table2[West])');
  api.asc_nativeGetFile();
`);
for (const refs of [['B1', 'G1'], ['G1', 'B1']]) {
  const run = openDesktop(pairBook);
  run(`copyTo('B6:D7', ${JSON.stringify(refs)})`);
  for (const action of ['paste', 'undo', 'redo']) {
    if (action === 'undo') run('api.asc_Undo()');
    if (action === 'redo') run('api.asc_Redo()');
    const undo = action === 'undo';
    const names = ['City', 'Item', 'Cost'];
    checkSavedState('Mixed tables ' + refs + ' ' + action, run, (label, editor) => {
      const tables = undo ? [before[1], ['East', 'West', 'North']] : [names, names];
      same(label, editor(`
        ws().TableParts.map(t => t.TableColumns.map((col, i) => {
          var cell = ws().getCell3(t.Ref.r1, t.Ref.c1 + i);
          return [col.Name, cell.getValueWithoutFormat(), cell.isFormula()];
        }))
      `), tables.map(row => row.map(name => [name, name, false])));
      same(label + ' references', editor(`
        ['D2', 'I2', 'K1', 'K2'].map(ref => {
          var cell = ws().getRange2(ref);
          return [cell.getFormula(), cell.getValueWithoutFormat()];
        })
      `), undo
        ? [['', '3'], ['', '6'], ['SUM(Table1[Column2])', '2'], ['SUM(Table2[West])', '5']]
        : [['C2+2', '5'], ['H2+2', '5'], ['SUM(Table1[Item])', '3'], ['SUM(Table2[Item])', '3']]);
    });
  }
}

const plainBook = openCellEditor({ sdkjsRoot })(`
  ws().getRange2('B6').setValue('City');
  ws().getRange2('C6').setValue('Item');
  ws().getRange2('B7').setValue('3');
  ws().getRange2('C7').setValue('=B7+2');
  api.asc_nativeGetFile();
`);
const plain = openDesktop(plainBook);
plain("copyTo('B6:C7', 'B1')");
checkSavedState('Mixed block without table', plain, (label, editor) => {
  same(label, editor(`
    [ws().TableParts.length, ws().getRange2('B1').getValueWithoutFormat(),
      ws().getRange2('C1').getValueWithoutFormat(), ws().getRange2('C2').getFormula(),
      ws().getRange2('C2').getValueWithoutFormat()]
  `), [0, 'City', 'Item', 'B2+2', '5']);
});

// A formula beside the table is on the header row but outside its columns.
const beside = openDesktop(mixedBook);
beside("ws().getRange2('E6').setValue('=LEN(B6)'); copyTo('B6:E6', 'B1')");
checkSavedState('Formula beside headers', beside, (label, editor) => {
  checkHeaders(label, editor, ['City', 'Item', 'Cost']);
  same(label + ' formula', editor(`
    [ws().getRange2('E1').getFormula(), ws().getRange2('E1').getValueWithoutFormat()]
  `), ['LEN(B1)', '4']);
});

// A multicell array cannot be frozen one header at a time. Reject the
// whole paste before any destination is written, even if the array starts
// outside the table. Pasting just the values remains possible.
const arrayBook = openCellEditor({ sdkjsRoot, data })(`
  var target = ws().getRange2('A8:B8');
  target.setValue('={1,2}', null, true, target.bbox);
  ws().getRange2('C8').setValue('Literal');
  api.asc_nativeGetFile();
`);
for (const dest of ['A1', 'A1:C1', ['A1', 'F1'], ['F1', 'A1']]) {
  const label = 'Array crossing into the header ' + dest;
  const run = openDesktop(arrayBook);
  const initial = run('AscCommon.History.Index');
  run(`
    var errors = [];
    api.wb.handlers.add('asc_onError', id => errors.push(id));
    copyTo('A8:C8', ${JSON.stringify(dest)});
  `);
  same(label + ' refused', run('errors.includes(Asc.c_oAscError.ID.CannotChangeFormulaArray)'), true);
  same(label + ' history', run('AscCommon.History.Index'), initial);
  checkSavedState(label, run, (name, editor) => {
    same(name, editor(headers), before);
    same(name + ' other destination', editor(`
      ['F1', 'G1', 'H1'].map(ref => ws().getRange2(ref).getValueWithoutFormat())
    `), ['', '', '']);
  });
}

// The special paste dialog starts its own undo transaction. Rejecting an
// array must preserve the undo and redo entries on either side of it.
const verticalBook = openCellEditor({ sdkjsRoot, data })(`
  var target = ws().getRange2('A8:A9');
  target.setValue('={1;2}', null, true, target.bbox);
  api.asc_nativeGetFile();
`);
for (const [book, source, mode] of [
  [verticalBook, 'A8:A9', 'transpose'],
  [arrayBook, 'A8:B8', 'formulaNumberFormat']
]) {
  const run = openDesktop(book);
  run("copyTo('B6', 'A1'); copyTo('C6', 'A1'); api.asc_Undo()");
  const state = `(function () {
    var history = AscCommon.History;
    return [history.Index, history.Transaction, history.Can_Undo(), history.Can_Redo(),
      !!AscCommon.g_specialPasteHelper.bIsEndTransaction];
  })()`;
  const initial = run(state);
  const read = "ws().getRange2('A1').getValueWithoutFormat()";
  same(mode + ' before rejection', run(read), 'City');
  run(`
    var errors = [];
    api.wb.handlers.add('asc_onError', id => errors.push(id));
    copyTo('${source}', 'B1', '${mode}');
  `);
  same(mode + ' refused', run('errors.includes(Asc.c_oAscError.ID.CannotChangeFormulaArray)'), true);
  same(mode + ' history', run(state), initial);
  checkHeaders(mode + ' unchanged', run, before[1]);
  run('api.asc_Redo()');
  same(mode + ' prior redo', run(read), 'Item');
  run('api.asc_Undo(); api.asc_Undo()');
  same(mode + ' prior undo', run(read), 'Label');
}

for (const [label, paste, name] of [
  ['Paste link', "copyTo('B6', 'B1', 'link')", 'City'],
  ['Formula from text', `select('B1'); api.asc_PasteData(AscCommon.c_oAscClipboardDataFormat.Text, '="Cost"')`, 'Cost']
]) {
  const run = openDesktop(data);
  run(paste);
  checkSavedState(label, run, (step, editor) => {
    checkHeaders(step, editor, [name, 'Column2', 'Column3']);
  });
}

// Transpose from the floating menu normally replaces the previous paste.
// If the new shape overlaps a header, keep the original vertical array.
const floating = openDesktop(verticalBook);
const currentArray = `['A1', 'A2', 'B1'].map(function (ref) {
  var cell = ws().getRange2(ref);
  return [cell.getValueWithFormat(), cell.getFormula()];
})`;
const vertical = [['1', '{1;2}'], ['2', '{1;2}'], ['Column1', '']];
floating("copyTo('A8:A9', 'A1')");
same('Vertical paste before transpose', floating(currentArray), vertical);
const transposeMenu = `
  var errors = [];
  api.wb.handlers.add('asc_onError', id => errors.push(id));
  var props = new Asc.SpecialPasteProps();
  props.asc_setProps(Asc.c_oSpecialPasteProps.transpose);
  api.asc_SpecialPasteData(props);
`;
floating(transposeMenu);
same('Transpose from menu refused', floating('errors.includes(Asc.c_oAscError.ID.CannotChangeFormulaArray)'), true);
same('Menu rejection ends transaction', floating('AscCommon.History.Transaction'), 0);
same('Menu rejection keeps paste', floating(currentArray), vertical);
floating('api.asc_Undo()');
same('Undo original paste', floating(currentArray), [['Label', ''], ['Data', ''], ['Column1', '']]);
floating('api.asc_Redo()');
checkSavedState('Redo original paste', floating, (label, editor) => {
  same(label, editor(currentArray), vertical);
});

const allowed = openDesktop(data);
allowed("copyTo('B6:C6', 'A1')");
allowed(transposeMenu);
const firstColumn = "['A1', 'A2'].map(ref => ws().getRange2(ref).getValueWithFormat())";
same('Menu transpose allowed', allowed(firstColumn), ['City', 'Item']);
allowed('api.asc_Undo()');
same('Undo menu transpose', allowed(firstColumn), ['Label', 'Data']);
allowed('api.asc_Redo()');
same('Redo menu transpose', allowed(firstColumn), ['City', 'Item']);

// The floating menu replaces a successful paste. A partial overlap with
// an existing array must leave the first paste and the save path intact.
function collisionBook(withTable) {
  return openCellEditor({ sdkjsRoot })(`
    ws().getRange2('A1').setValue('Keep');
    ws().getRange2('A2').setValue('Data');
    ws().getRange2('E8').setValue('Marker');
    ws().getRange2('F8').setValue('Later');
    var block = ws().getRange2('B1:B2');
    block.setValue('={7;8}', null, true, block.bbox);
    if (${withTable}) {
      ws().getRange2('C1').setValue('Header');
      ws().getRange2('D1').setValue('Header2');
      ws().autoFilters.addAutoFilter('TableStyleLight1', new Asc.Range(2, 0, 3, 1), true);
      var source = ws().getRange2('A8:A9');
      source.setValue('={1;2}', null, true, source.bbox);
    } else {
      ws().getRange2('A8').setValue('One');
      ws().getRange2('A9').setValue('Two');
      ws().getRange2('B8').setValue('Two');
    }
    api.asc_nativeGetFile();
  `);
}

const collisionCells = `['A1', 'A2', 'B1', 'B2', 'E7'].map(function (ref) {
  var cell = ws().getRange2(ref);
  return [cell.getValueWithFormat(), cell.getFormula()];
})`;
const collisionHistory = `(function () {
  var h = AscCommon.History;
  return [h.Index, h.Transaction, h.Can_Undo(), h.Can_Redo(),
    ws().workbook.dependencyFormulas.lockCounter, !!AscCommon.g_specialPasteHelper.bIsEndTransaction];
})()`;
const untouched = [['Keep', ''], ['Data', '']];
const neighborAndMarker = [['7', '{7;8}'], ['8', '{7;8}'], ['Marker', '']];
function checkCollision(run, label, history, expected) {
  same(label + ' refused', run('errors.includes(Asc.c_oAscError.ID.CannotChangeFormulaArray)'), true);
  same(label + ' history and calculation', run(collisionHistory), history);
  same(label + ' content', run(collisionCells), expected);
  run('saveAs()');
  const faults = run('takeSaveFaults()');
  same(label + ' save', faults, []);
  const reopen = faults.length ? null : openCellEditor({ sdkjsRoot, data: run('lastWritten()') });
  same(label + ' reopened', reopen && reopen(collisionCells), expected);
}

const plainArray = collisionBook(false);
for (const withTable of [false, true]) {
  const run = openDesktop(withTable ? collisionBook(true) : plainArray);
  const label = withTable ? 'Transpose array beside table' : 'Transpose text without table';
  run("copyTo('E8', 'E7'); copyTo('A8:A9', 'A1')");
  const pasted = withTable ? [['1', '{1;2}'], ['2', '{1;2}']] : [['One', ''], ['Two', '']];
  const expected = pasted.concat(neighborAndMarker);
  same(label + ' before', run(collisionCells), expected);
  const history = run(collisionHistory);
  run(transposeMenu);
  checkCollision(run, label, history, expected);
  run('api.asc_Undo()');
  same(label + ' undo', run(collisionCells), untouched.concat(neighborAndMarker));
  run('api.asc_Redo()');
  same(label + ' redo', run(collisionCells), expected);
}

// Direct special paste must not discard an existing redo entry either.
for (const mode of ['pasteOnlyFormating', 'valueAllFormating', 'pasteOnlyValues',
  'formulaAllFormatting', 'formulaNumberFormat']) {
  const run = openDesktop(plainArray);
  run("copyTo('E8', 'E7'); copyTo('F8', 'E7'); api.asc_Undo()");
  const history = run(collisionHistory);
  run(`
    var errors = [];
    api.wb.handlers.add('asc_onError', id => errors.push(id));
    copyTo('A8:B8', 'A1', '${mode}');
  `);
  checkCollision(run, mode, history, untouched.concat(neighborAndMarker));
  run('api.asc_Redo()');
  same(mode + ' redo after rejection', run("ws().getRange2('E7').getValueWithoutFormat()"), 'Later');
}

// A first paste can hide the original array. Undoing it to inspect the
// destination changes the array metadata, so check the original shape.
const coveredBook = openCellEditor({ sdkjsRoot })(`
  var original = ws().getRange2('A1:A2');
  original.setValue('={7;8}', null, true, original.bbox);
  ws().getRange2('A8').setValue('One');
  ws().getRange2('A9').setValue('Two');
  ws().getRange2('E8').setValue('Marker');
  api.asc_nativeGetFile();
`);
const covered = openDesktop(coveredBook);
covered("copyTo('E8', 'E7'); copyTo('A8:A9', 'A1')");
const coveredHistory = covered(collisionHistory);
const coveredState = [['One', ''], ['Two', ''], ['', ''], ['', ''], ['Marker', '']];
same('First paste covers entire array', covered(collisionCells), coveredState);
covered(transposeMenu);
checkCollision(covered, 'Transpose onto covered array', coveredHistory, coveredState);
covered('api.asc_Undo()');
same('Undo uncovers array', covered(firstColumn), ['7', '8']);
covered('api.asc_Redo()');
same('Redo covers array again', covered(collisionCells), coveredState);

// An array created by the first paste is being replaced, not split.
const replaceable = openDesktop(verticalBook);
replaceable("copyTo('A8:A9', 'F1')");
replaceable(transposeMenu);
same('Replace the newly pasted array', replaceable('errors'), []);
const orientation = "['F1', 'F2', 'G1'].map(ref => ws().getRange2(ref).isFormula())";
same('Transpose newly pasted array', replaceable(orientation), [true, false, true]);
replaceable('api.asc_Undo()');
same('Undo accepted transpose', replaceable(orientation), [false, false, false]);
replaceable('api.asc_Redo()');
same('Redo accepted transpose', replaceable(orientation), [true, false, true]);

const partialArray = openDesktop(arrayBook);
const beforeArray = partialArray('AscCommon.History.Index');
partialArray(`
  var errors = [];
  api.wb.handlers.add('asc_onError', id => errors.push(id));
  copyTo('B8', 'B1');
`);
same('Partial array refused', partialArray('errors.includes(Asc.c_oAscError.ID.CannotChangeFormulaArray)'), true);
same('Partial array history', partialArray('AscCommon.History.Index'), beforeArray);
same('Partial array destination', partialArray(headers), before);
partialArray("copyTo('B8', 'B1', 'pasteOnlyValues')");
checkSavedState('Secondary array value', partialArray, (label, editor) => {
  checkHeaders(label, editor, ['2', 'Column2', 'Column3']);
});

const arrayValues = openDesktop(arrayBook);
arrayValues("copyTo('A8:C8', 'A1', 'pasteOnlyValues')");
checkSavedState('Array values into headers', arrayValues, (label, editor) => {
  same(label, editor(headers), [['1', '2', 'Literal', 'Column3'], ['2', 'Literal', 'Column3']]);
});

const outsideTable = openDesktop(arrayBook);
outsideTable("copyTo('A8:C8', 'F1')");
checkSavedState('Array outside table', outsideTable, (label, editor) => {
  same(label, editor(`
    ['F1', 'G1', 'H1'].map(ref => {
      var cell = ws().getRange2(ref);
      return [cell.getFormula(), cell.getValueWithoutFormat()];
    })
  `), [['{1,2}', '1'], ['{1,2}', '2'], ['', 'Literal']]);
});

// Match the floating menu after a normal paste on a sheet without a table.
const plainColumns = openCellEditor({ sdkjsRoot })(`
  ws().getRange2('A1').setValue('Keep');
  ws().getRange2('A2').setValue('22');
  ws().getRange2('G1').setValue('Other');
  ws().getRange2('G2').setValue('=3+4');
  ws().getRange2('G2').setNumFormat('0.00');
  ws().setColWidth(28, 6, 6);
  api.asc_nativeGetFile();
`);
for (const ref of ['G1:G2', 'G:G']) {
  for (const mode of ['pasteOnlyFormating', 'valueAllFormating']) {
    const run = openDesktop(plainColumns);
    const label = ref + ' via menu ' + mode;
    const read = `['A1', 'A2'].map(function (ref) {
      var cell = ws().getRange2(ref);
      return [cell.getValueWithFormat(), cell.getFormula()];
    })`;
    const values = mode === 'valueAllFormating';
    const expected = values ? [['Other', ''], ['7.00', '']] : [['Keep', ''], ['22.00', '']];
    run(`
      copyTo('${ref}', 'A1');
      var props = new Asc.SpecialPasteProps();
      props.asc_setProps(Asc.c_oSpecialPasteProps.${mode});
      api.asc_SpecialPasteData(props);
    `);
    same(label + ' visible width', run('view().getColumnWidth(0) === view().getColumnWidth(6)'), ref === 'G:G');
    checkSavedState(label, run, (step, editor) => {
      same(step, editor(read), expected);
      same(step + ' width', editor('ws().getColWidth(0) === ws().getColWidth(6)'), ref === 'G:G');
    });
    run('api.asc_Undo()');
    same(label + ' undo', run(read), [['Keep', ''], ['22', '']]);
    run('api.asc_Redo()');
    same(label + ' redo', run(read), expected);
  }
}

// Whole-column paste must keep the chosen mode through validation and
// writing. Width handling must not turn a format-only paste into a write.
const columnBook = openCellEditor({ sdkjsRoot, data })(`
  ws().getRange2('G1').setValue('Other');
  ws().getRange2('G2').setValue('=3+4');
  ws().getRange2('G2').setNumFormat('0.00');
  api.asc_nativeGetFile();
`);
function checkColumnPaste(dest, mode) {
  const label = mode + ' G:G to ' + dest;
  const run = openDesktop(columnBook);
  const values = mode === 'valueAllFormating';
  const inside = dest === 'B1';
  const original = inside ? '1' : 'Data';
  const ref = inside ? 'B2' : 'A2';
  const pasted = inside
    ? [['Label', 'Other', 'Column2', 'Column3'], ['Other', 'Column2', 'Column3']]
    : [['Other', ...before[1]], before[1]];
  run(`copyTo('G:G', '${dest}', '${mode}')`);
  for (const action of ['paste', 'undo', 'redo']) {
    if (action === 'undo') run('api.asc_Undo()');
    if (action === 'redo') run('api.asc_Redo()');
    const changed = action !== 'undo';
    const written = values && changed;
    const display = written ? '7.00' : (changed && inside ? '1.00' : original);
    checkSavedState(label + ' ' + action, run, (name, editor) => {
      same(name + ' header', editor(headers), written ? pasted : before);
      same(name + ' data', editor(`
        var target = ws().getRange2('${ref}');
        [target.getFormula(), target.getValueWithoutFormat(), target.getValueWithFormat()]
      `), ['', written ? '7' : original, display]);
    });
  }
}
for (const dest of ['A1', 'B1']) {
  checkColumnPaste(dest, 'pasteOnlyFormating');
  checkColumnPaste(dest, 'valueAllFormating');
}

const columnArray = openCellEditor({ sdkjsRoot, data })(`
  var target = ws().getRange2('G1:H1');
  target.setValue('={1,2}', null, true, target.bbox);
  api.asc_nativeGetFile();
`);
for (const mode of ['pasteOnlyFormating', 'valueAllFormating']) {
  const run = openDesktop(columnArray);
  run(`copyTo('G:H', 'B1', '${mode}')`);
  const names = mode === 'pasteOnlyFormating' ? before[1] : ['1', '2', 'Column3'];
  checkSavedState(mode + ' with array in full columns', run, (label, editor) => {
    checkHeaders(label, editor, names);
  });
}


finish();
