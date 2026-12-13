// Checks dragging a page break in the page break preview of src/sdkjs, with
// the sdkjs patches applied. A break moves as in Excel: dragged towards the
// start of its page it becomes a manual break there; dragged away, so that the
// page no longer fits the paper, the print scale goes down until it fits;
// dropped on an edge of the printed range it is removed instead of written
// where it would break nothing. A break that was moved is saved as a manual
// break, and it is one made by a pivot table only when it already was.
//
// A sheet may print several ranges, each with its own pages and breaks: a break
// of a column says which rows it is for (min and max), a break of a row which
// columns. A gesture changes the breaks of the range the pointer is in and no
// other, also when another range has a break with the same index or holds the
// range, and undo puts every break back with its range, man and pt. A page
// that fits the paper at no scale leaves the scale as it is.
//
// The gesture is the one cell/view/EventsController.js makes: the view says
// what is under the pointer (getCursorTypeFromXY), the press and every move
// trigger "moveResizeRangeHandle" and the release
// "moveResizeRangeHandleDone". The sheet view runs in a node vm
// (scripts/sdkjs-cell-test-harness.mjs): columns are 64 px wide and rows 15 px
// high, so at 100 % an A4 page holds 10 columns and 65 rows, and the sheet of
// 24 columns and 120 rows has automatic breaks before K, before U and before
// row 66. Breaks are numbered as in the file: the index, from 0, of the first
// column or row after the break.
//
// The save check writes the workbook with BinaryFileWriter, the format the app
// hands to x2t to produce the xlsx, and opens it again. With an x2t folder
// (x2t and its libraries, scripts/get-x2t-ci.sh) the xlsx is written too and
// its rowBreaks, colBreaks and pageSetup are read.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-page-break-drag.mjs [path/to/sdkjs [path/to/x2t-folder]]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { openCellEditor } from './sdkjs-cell-test-harness.mjs';
import { makeReport } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const x2tDir = process.argv[3];
const { same, finish } = makeReport();

const HELPERS = `
  function fill(rows, cols) {
    for (var r = 0; r < rows; r++)
      for (var c = 0; c < cols; c++)
        ws().getRange3(r, c, r, c).setValue('1');
  }
  function breakList(list) {
    if (!list) return [];
    return list.getBreaks().map(function (item) { return { id: item.id, min: item.min, max: item.max, man: item.man, pt: item.pt }; });
  }
  function ids(list) { return breakList(list).map(function (item) { return item.id; }); }
  function scale() { return ws().PagePrintOptions.asc_getPageSetup().asc_getScale(); }
  function sheet() { return { cols: ids(ws().colBreaks), rows: ids(ws().rowBreaks), scale: scale() }; }
  // What is saved: every break with its range, man and pt, and the scale.
  function saved() { return { cols: breakList(ws().colBreaks), rows: breakList(ws().rowBreaks), scale: scale() }; }
  // The same and the pages they give.
  function layout() { return { cols: breakList(ws().colBreaks), rows: breakList(ws().rowBreaks), scale: scale(), pages: pageNames() }; }
  // The index of the last point: it moves by one for every undoable change.
  function historyPoints() { return AscCommon.History.Index; }
  function select(ref) {
    var range = ws().getRange2(ref).bbox;
    ws().selectionRange.ranges = [range];
    ws().selectionRange.activeCell = new AscCommon.CellBase(range.r1, range.c1);
  }
  // Set Print Area with several ranges selected: the sheet prints each of them.
  function printRanges(refs) {
    select(refs[0]);
    ws().selectionRange.ranges = refs.map(function (ref) { return ws().getRange2(ref).bbox; });
    api.asc_ChangePrintArea(Asc.c_oAscChangePrintAreaType.set);
  }
  function insertBreak(ref) {
    select(ref);
    api.asc_InsertPageBreak();
  }
  // Press on from, move to to when it is given, release. Returns the cursor over from.
  function drag(from, to) {
    refreshPages();
    var target = view().getCursorTypeFromXY(from.x, from.y);
    if (!target || !target.pageBreakSelectionType) return 'no page break under the pointer';
    api.wb._onMoveResizeRangeHandle(from.x, from.y, target);
    if (to) api.wb._onMoveResizeRangeHandle(to.x, to.y, target);
    api.wb._onMoveResizeRangeHandleDone(target.pageBreakSelectionType);
    return target.cursor;
  }
  // The pointer is on the line of the break, in row 6 (or in the row given,
  // from 0) or in column D, and is released inside the column or row that the
  // break is to come before.
  function onColumnBreak(col, row) { return { x: columnLeft(col), y: rowTop(row === undefined ? 5 : row) + 4 }; }
  function onRowBreak(row) { return { x: columnLeft(3) + 5, y: rowTop(row) }; }
  function dragColumnBreak(col, toCol, row) {
    var from = onColumnBreak(col, row);
    return drag(from, { x: columnLeft(toCol) + 5, y: from.y });
  }
  function dragRowBreak(row, toRow) { return drag(onRowBreak(row), { x: columnLeft(3) + 5, y: rowTop(toRow) + 4 }); }
  function undo() { AscCommon.History.Undo(); }
  function redo() { AscCommon.History.Redo(); }
`;

// A fresh editor on a sheet of 24 columns and 120 rows (or of the size given)
// in page break preview, or on a saved workbook.
function openEditor(data, { rows = 120, cols = 24, width = 2000 } = {}) {
  const run = openCellEditor({ sdkjsRoot, data, width, height: 1400 });
  run(HELPERS);
  if (!data) {
    run(`
      fill(${rows}, ${cols});
      api.asc_SetSheetViewType(Asc.c_oAscESheetViewType.pageBreakPreview);
    `);
  }
  return run;
}

// The gesture gives the layout expected, undo the one before it, redo the
// expected one again.
function checkGesture(label, gesture, before, after) {
  same(label + ': before', run('layout()'), before);
  run(gesture);
  same(label, run('layout()'), after);
  run('undo()');
  same(label + ', undo', run('layout()'), before);
  run('redo()');
  same(label + ', redo', run('layout()'), after);
}

// A break as breakList gives it. A break of a sheet that prints no range has
// no min: it is for every row or column up to max.
function brk(id, min, max, man = true, pt = null) {
  return { id, min, max, man, pt };
}

// A workbook written with BinaryFileWriter has the breaks and scale expected
// when opened again. It is kept for the xlsx check at the end.
const xlsxChecks = [];
function checkSaved(label, expected, xlsx) {
  const bin = run('api.asc_nativeGetFile()');
  same(label + ': before saving', run('saved()'), expected);
  const reopen = openEditor(bin);
  same(label + ': saved and opened again', reopen('saved()'), expected);
  xlsxChecks.push({ label, bin, ...xlsx });
}

let run = openEditor(null);
same('the sheet: three pages across, two down', run('pageNames()'), ['A1:J65', 'K1:T65', 'U1:X65', 'A66:J120', 'K66:T120', 'U66:X120']);

// --- Towards the start of the page: a manual break, the scale stays ---
same('column break dragged left: the resize cursor is on it', run('dragColumnBreak(10, 7)'), 'ew-resize');
same('column break dragged left: break before H', run('sheet()'), { cols: [7], rows: [], scale: 100 });
same('column break dragged left: the first page ends at G', run('pageNames()[0]'), 'A1:G65');
run('undo()');
same('row break dragged up: the resize cursor is on it', run('dragRowBreak(65, 40)'), 'ns-resize');
same('row break dragged up: break before row 41', run('sheet()'), { cols: [], rows: [40], scale: 100 });
same('row break dragged up: the first page ends at row 40', run('pageNames()[0]'), 'A1:J40');
run('undo()');
same('undo: the sheet is as it was', run('sheet()'), { cols: [], rows: [], scale: 100 });

// --- Away from the start of the page: the scale goes down until the page fits ---
run('var pointsBefore = historyPoints(); dragColumnBreak(10, 13);');
same('column break dragged right: break before N, smaller scale', run('sheet()'), { cols: [13], rows: [], scale: 79 });
same('column break dragged right: the first page ends at M', run('pageNames()[0]'), 'A1:M82');
same('column break dragged right: one history point', run('historyPoints() - pointsBefore'), 1);
run('undo()');
same('column break dragged right, undo: break and scale are back', run('sheet()'), { cols: [], rows: [], scale: 100 });
run('redo()');
same('column break dragged right, redo', run('sheet()'), { cols: [13], rows: [], scale: 79 });
run('undo()');

run('dragRowBreak(65, 80);');
same('row break dragged down: break before row 81, smaller scale', run('sheet()'), { cols: [], rows: [80], scale: 81 });
same('row break dragged down: the first page ends at row 80', run('pageNames()[0]'), 'A1:L80');
run('undo()');

// --- Dropped on an edge of the printed range: no break is written there ---
run('dragColumnBreak(10, 26);');
same('column break dragged past the last column: no break, every column on the page', run('sheet()'), { cols: [], rows: [], scale: 42 });
same('column break dragged past the last column: one page across', run('pageNames()'), ['A1:X120']);
run('undo()');
run('var pointsBeforeClick = historyPoints(); drag(onColumnBreak(10), null);');
same('press and release without moving: nothing changes', run('[sheet(), historyPoints() - pointsBeforeClick]'), [{ cols: [], rows: [], scale: 100 }, 0]);

// --- Manual breaks: the ones that are not dragged stay as they are ---
// Insert Page Break at E31: a break before column E and one before row 31.
run(`
  select('E31');
  api.asc_InsertPageBreak();
  var rowBreaksBefore = JSON.stringify(breakList(ws().rowBreaks));
`);
same('manual breaks: before E and before row 31', run('sheet()'), { cols: [4], rows: [30], scale: 100 });
same('manual breaks: the pages across', run('pageNames().slice(0, 3)'), ['A1:D30', 'E1:N30', 'O1:X30']);
run('dragColumnBreak(14, 12);');
same('automatic break dragged left next to a manual one: both are there', run('sheet()'), { cols: [4, 12], rows: [30], scale: 100 });
run('dragColumnBreak(4, 8);');
same('manual break dragged right on a page with room: it moves, the scale stays', run('sheet()'), { cols: [8, 12], rows: [30], scale: 100 });
run('dragColumnBreak(8, 0);');
same('manual break dragged to the first column: it is removed', run('sheet()'), { cols: [12], rows: [30], scale: 100 });
same('the row break that was not dragged is unchanged', run('JSON.stringify(breakList(ws().rowBreaks))'), run('rowBreaksBefore'));
run('dragRowBreak(30, 20);');
same('manual row break dragged up: it moves', run('sheet()'), { cols: [12], rows: [20], scale: 100 });
// The page of the break before M starts at the automatic break before K: K to V is 12 columns.
run('dragColumnBreak(12, 22);');
same('manual break dragged right past what fits: it moves, smaller scale', run('sheet()'), { cols: [22], rows: [20], scale: 85 });
same('manual break dragged right past what fits: the page before it ends at V', run('pageNames().slice(0, 3)'), ['A1:L20', 'M1:V20', 'W1:X20']);

// --- Save and open again ---
const expected = run('({ cols: breakList(ws().colBreaks), rows: breakList(ws().rowBreaks), scale: scale() })');
// pt marks a break made by a pivot table: a break moved by hand is not one.
same('before saving: one manual break each way, not of a pivot table', expected, {
  cols: [{ id: 22, min: null, max: 1048575, man: true, pt: null }],
  rows: [{ id: 20, min: null, max: 16383, man: true, pt: null }],
  scale: 85,
});
const saved = run('api.asc_nativeGetFile()');
run = openEditor(saved);
const reopened = run('({ cols: breakList(ws().colBreaks), rows: breakList(ws().rowBreaks), scale: scale() })');
same('saved and opened again: the same breaks', [ids(reopened.cols), ids(reopened.rows)], [[22], [20]]);
same('saved and opened again: both manual, not of a pivot table', [reopened.cols[0].man, reopened.rows[0].man, reopened.cols[0].pt, reopened.rows[0].pt], [true, true, null, null]);
same('saved and opened again: the same scale', reopened.scale, 85);

function ids(list) {
  return list.map((item) => item.id);
}

// --- A printed range (Print_Area): a break never lands outside it ---
run = openEditor(null);
run(`
  select('A1:P100');
  api.asc_ChangePrintArea(Asc.c_oAscChangePrintAreaType.set);
`);
same('print area A1:P100: two pages across', run('pageNames().slice(0, 2)'), ['A1:J65', 'K1:P65']);
run('dragColumnBreak(10, 18);');
same('print area: break dragged past its last column: no break, its columns on one page', run('[sheet(), pageNames()[0]]'), [{ cols: [], rows: [], scale: 64 }, 'A1:P100']);
run('undo()');
run('dragColumnBreak(10, 8);');
same('print area: break dragged left: a break for the rows of the area', run('breakList(ws().colBreaks)'), [{ id: 8, min: 0, max: 99, man: true, pt: null }]);

// --- A hidden first column and row: the page is measured as it is printed ---
run = openEditor(null);
run(`
  ws().setColHidden(true, 0, 0);
  ws().setRowHidden(true, 0, 0);
  view().changeWorksheet('update', { reinitRanges: true });
`);
same('hidden column A and row 1: eleven columns on the first page', run('pageNames().slice(0, 2)'), ['A1:K66', 'L1:U66']);
run('dragColumnBreak(11, 13);');
same('hidden column A and row 1: break dragged right: the scale for the columns that print', run('sheet()'), { cols: [13], rows: [], scale: 85 });

// --- Two printed ranges: a break with the same index in the other one stays ---
// A1:V50 and A70:V130 print three pages across each, with automatic breaks
// before K and before U. Insert Page Break at K70 gives the lower range a
// manual break before K (and one before row 70, its first row, which breaks
// nothing).
const upper = [0, 49];
const lower = [69, 129];
const lowerFirstRow = brk(69, 0, 21);
run = openEditor(null, { rows: 130, cols: 22 });
run(`
  printRanges(['A1:V50', 'A70:V130']);
  insertBreak('K70');
`);
const twoRanges = {
  cols: [brk(10, ...lower)],
  rows: [lowerFirstRow],
  scale: 100,
  pages: ['A1:J50', 'K1:T50', 'U1:V50', 'A70:J130', 'K70:T130', 'U70:V130'],
};
checkGesture('two ranges: automatic break of the upper one dragged right: a break of its own, the lower one keeps its break', 'dragColumnBreak(10, 13)', twoRanges, {
  cols: [brk(10, ...lower), brk(13, ...upper)],
  rows: [lowerFirstRow],
  scale: 79,
  pages: ['A1:M50', 'N1:V50', 'A70:J130', 'K70:V130'],
});
run('undo()');
checkGesture('two ranges: automatic break of the upper one dragged left: a break of its own, the lower one keeps its break', 'dragColumnBreak(10, 7)', twoRanges, {
  cols: [brk(7, ...upper), brk(10, ...lower)],
  rows: [lowerFirstRow],
  scale: 100,
  pages: ['A1:G50', 'H1:Q50', 'R1:V50', 'A70:J130', 'K70:T130', 'U70:V130'],
});
run('undo()');
// A manual break before K in the upper range too: the one of the lower range
// was made first.
run(`insertBreak('K1');`);
checkGesture('two ranges: manual break of the upper one dragged right: it moves, the one of the lower range stays', 'dragColumnBreak(10, 13)', {
  ...twoRanges,
  cols: [brk(10, ...lower), brk(10, ...upper)],
}, {
  cols: [brk(10, ...lower), brk(13, ...upper)],
  rows: [lowerFirstRow],
  scale: 79,
  pages: ['A1:M50', 'N1:V50', 'A70:J130', 'K70:V130'],
});
run('undo()');
// A break before H in the upper range, dragged past its break before K.
run(`insertBreak('H1');`);
checkGesture('two ranges: break dragged over another one: undo puts that one back in its range', 'dragColumnBreak(7, 13)', {
  cols: [brk(7, ...upper), brk(10, ...lower), brk(10, ...upper)],
  rows: [lowerFirstRow],
  scale: 100,
  pages: ['A1:G50', 'H1:J50', 'K1:T50', 'U1:V50', 'A70:J130', 'K70:T130', 'U70:V130'],
}, {
  cols: [brk(10, ...lower), brk(13, ...upper)],
  rows: [lowerFirstRow],
  scale: 79,
  pages: ['A1:M50', 'N1:V50', 'A70:J130', 'K70:V130'],
});
checkSaved('two ranges', { cols: [brk(10, ...lower), brk(13, ...upper)], rows: [lowerFirstRow], scale: 79 }, {
  rowBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '69', min: '0', max: '21', man: '1' }] },
  colBreaks: { count: '2', manualBreakCount: '2', breaks: [{ id: '10', min: '69', max: '129', man: '1' }, { id: '13', min: '0', max: '49', man: '1' }] },
  scale: '79',
});

// The lower range has a break before N: the upper one gets its own there.
run = openEditor(null, { rows: 130, cols: 22 });
run(`
  printRanges(['A1:V50', 'A70:V130']);
  insertBreak('N70');
`);
checkGesture('two ranges: break dragged to the index of a break of the other range: undo takes back the new one', 'dragColumnBreak(10, 13)', {
  cols: [brk(13, ...lower)],
  rows: [lowerFirstRow],
  scale: 100,
  pages: ['A1:J50', 'K1:T50', 'U1:V50', 'A70:J130', 'K70:M130', 'N70:V130'],
}, {
  cols: [brk(13, ...lower), brk(13, ...upper)],
  rows: [lowerFirstRow],
  scale: 79,
  pages: ['A1:M50', 'N1:V50', 'A70:M130', 'N70:V130'],
});

// A break before Q made before the sheet printed ranges is for every row. Moved
// in the upper range it becomes a break of that range, as any moved break.
run = openEditor(null, { rows: 130, cols: 22 });
run(`
  insertBreak('Q1');
  printRanges(['A1:V50', 'A70:V130']);
  insertBreak('N70');
`);
checkGesture('two ranges: break for every row dragged to the index of a break of the other range: undo puts it back', 'dragColumnBreak(16, 13)', {
  cols: [brk(13, ...lower), brk(16, null, 1048575)],
  rows: [lowerFirstRow],
  scale: 100,
  pages: ['A1:J50', 'K1:P50', 'Q1:V50', 'A70:J130', 'K70:M130', 'N70:P130', 'Q70:V130'],
}, {
  cols: [brk(13, ...lower), brk(13, ...upper)],
  rows: [lowerFirstRow],
  scale: 100,
  pages: ['A1:J50', 'K1:M50', 'N1:V50', 'A70:J130', 'K70:M130', 'N70:V130'],
});

// Both ranges have a page that ends at T: K to T in the upper one, M to T in
// the lower one. The page that is made to fit is the one of the range the
// pointer is in: M to Y is 13 columns.
run = openEditor(null, { rows: 130, cols: 30 });
run(`
  printRanges(['A1:AD50', 'A70:AD130']);
  insertBreak('M70');
  insertBreak('U70');
`);
checkGesture('two ranges: break of the lower one dragged right: the scale for its own page', 'dragColumnBreak(20, 25, 80)', {
  cols: [brk(12, ...lower), brk(20, ...lower)],
  rows: [brk(69, 0, 29)],
  scale: 100,
  pages: ['A1:J50', 'K1:T50', 'U1:AD50', 'A70:J130', 'K70:L130', 'M70:T130', 'U70:AD130'],
}, {
  cols: [brk(12, ...lower), brk(25, ...lower)],
  rows: [brk(69, 0, 29)],
  scale: 79,
  pages: ['A1:M50', 'N1:Z50', 'AA1:AD50', 'A70:L130', 'M70:Y130', 'Z70:AD130'],
});

// --- A printed range inside another one: the page is the one under the pointer ---
// B1:J40 is one page that ends at J, as the first page of A1:X130 does. The
// break before K of the outer range is dragged from below the inner range, in
// its first pages and in its second ones: A to M is 13 columns.
const nested = {
  cols: [],
  rows: [],
  scale: 100,
  pages: ['B1:J40', 'A1:J65', 'K1:T65', 'U1:X65', 'A66:J130', 'K66:T130', 'U66:X130'],
};
const nestedDragged = {
  cols: [brk(13, 0, 129)],
  rows: [],
  scale: 79,
  pages: ['B1:J40', 'A1:M82', 'N1:X82', 'A83:M130', 'N83:X130'],
};
run = openEditor(null, { rows: 130, cols: 24 });
run(`printRanges(['B1:J40', 'A1:X130']);`);
checkGesture('range inside another: break of the outer one dragged right in its first pages', 'dragColumnBreak(10, 13, 50)', nested, nestedDragged);
run = openEditor(null, { rows: 130, cols: 24 });
run(`printRanges(['B1:J40', 'A1:X130']);`);
checkGesture('range inside another: break of the outer one dragged right in its second pages', 'dragColumnBreak(10, 13, 70)', nested, nestedDragged);

// --- A page that fits the paper at no scale: the scale stays ---
// K to X are 600 px wide, a page each. At 10 %, the smallest scale, a page
// holds ten of them: K to V is twelve.
run = openEditor(null, { rows: 40, cols: 24, width: 9000 });
run(`
  ws().setColWidth(85, 10, 23);
  view().changeWorksheet('update', { reinitRanges: true });
`);
same('wide columns: 600 px each', run('columnLeft(12) - columnLeft(11)'), 600);
const widePages = ['A1:J40', 'K1:K40', 'L1:L40', 'M1:M40', 'N1:N40', 'O1:O40', 'P1:P40', 'Q1:Q40', 'R1:R40', 'S1:S40', 'T1:T40', 'U1:U40', 'V1:V40', 'W1:W40', 'X1:X40'];
checkGesture('wide columns: break dragged right past what fits at any scale: it moves, the scale stays', 'dragColumnBreak(11, 22)', {
  cols: [],
  rows: [],
  scale: 100,
  pages: widePages,
}, {
  cols: [brk(22, null, 1048575)],
  rows: [],
  scale: 100,
  pages: widePages,
});

// --- Breaks made by a pivot table (pt): they stay so when moved ---
// Insert Page Break at H31, then both breaks marked as a file with a pivot
// table has them; the one of the row is not manual.
run = openEditor(null);
run(`
  insertBreak('H31');
  ws().colBreaks.getBreaks()[0].setPt(true);
  ws().rowBreaks.getBreaks()[0].setPt(true);
  ws().rowBreaks.getBreaks()[0].setMan(false);
`);
const pivotRowBreak = brk(30, null, 16383, false, true);
const pivotBreaks = {
  cols: [brk(7, null, 1048575, true, true)],
  rows: [pivotRowBreak],
  scale: 100,
  pages: ['A1:G30', 'H1:Q30', 'R1:X30', 'A31:G95', 'H31:Q95', 'R31:X95', 'A96:G120', 'H96:Q120', 'R96:X120'],
};
checkGesture('pivot table break dragged left: it keeps pt', 'dragColumnBreak(7, 4)', pivotBreaks, {
  cols: [brk(4, null, 1048575, true, true)],
  rows: [pivotRowBreak],
  scale: 100,
  pages: ['A1:D30', 'E1:N30', 'O1:X30', 'A31:D95', 'E31:N95', 'O31:X95', 'A96:D120', 'E96:N120', 'O96:X120'],
});
run('undo()');
checkGesture('pivot table row break dragged up: manual now, it keeps pt', 'dragRowBreak(30, 20)', pivotBreaks, {
  cols: [brk(7, null, 1048575, true, true)],
  rows: [brk(20, null, 16383, true, true)],
  scale: 100,
  pages: ['A1:G20', 'H1:Q20', 'R1:X20', 'A21:G85', 'H21:Q85', 'R21:X85', 'A86:G120', 'H86:Q120', 'R86:X120'],
});
checkSaved('pivot table breaks', { cols: [brk(7, null, 1048575, true, true)], rows: [brk(20, null, 16383, true, true)], scale: 100 }, {
  rowBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '20', max: '16383', man: '1', pt: '1' }] },
  colBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '7', max: '1048575', man: '1', pt: '1' }] },
  scale: '100',
});
run('undo()');
// The automatic break before R is dragged over the one before H.
checkGesture('automatic break dragged over a pivot table break: undo puts it back with pt', 'dragColumnBreak(17, 5)', pivotBreaks, {
  cols: [brk(5, null, 1048575)],
  rows: [pivotRowBreak],
  scale: 100,
  pages: ['A1:E30', 'F1:O30', 'P1:X30', 'A31:E95', 'F31:O95', 'P31:X95', 'A96:E120', 'F96:O120', 'P96:X120'],
});
run('undo()');
checkGesture('pivot table break dragged to the first column: undo puts it back with pt', 'dragColumnBreak(7, 0)', pivotBreaks, {
  cols: [],
  rows: [pivotRowBreak],
  scale: 100,
  pages: ['A1:J30', 'K1:T30', 'U1:X30', 'A31:J95', 'K31:T95', 'U31:X95', 'A96:J120', 'K96:T120', 'U96:X120'],
});

// --- The xlsx that x2t writes from the saved workbooks ---
xlsxChecks.unshift({
  label: 'moved breaks',
  bin: saved,
  rowBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '20', max: '16383', man: '1' }] },
  colBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '22', max: '1048575', man: '1' }] },
  scale: '85',
});
if (x2tDir) {
  xlsxChecks.forEach(checkXlsx);
} else {
  console.log('note: no x2t folder given, the xlsx itself is not written');
}

function checkXlsx({ label, bin, rowBreaks, colBreaks, scale }) {
  const workDir = mkdtempSync(path.join(os.tmpdir(), 'page-break-drag-'));
  const binFile = path.join(workDir, 'Editor.bin');
  const xlsx = path.join(workDir, 'saved.xlsx');
  writeFileSync(binFile, bin);
  convertToXlsx(binFile, xlsx, workDir);
  const sheetXml = execFileSync('unzip', ['-p', xlsx, 'xl/worksheets/sheet1.xml'], { encoding: 'utf8' });
  same('xlsx, ' + label + ': rowBreaks', breaksOf(sheetXml, 'rowBreaks'), rowBreaks);
  same('xlsx, ' + label + ': colBreaks', breaksOf(sheetXml, 'colBreaks'), colBreaks);
  const pageSetup = sheetXml.match(/<pageSetup\b[^>]*>/);
  const written = pageSetup && pageSetup[0].match(/\bscale="([^"]*)"/);
  same('xlsx, ' + label + ': pageSetup scale', written && written[1], scale);
}

// The counts of a rowBreaks or colBreaks element and the id, min, max, man and pt of each brk.
function breaksOf(sheetXml, name) {
  const element = sheetXml.match(new RegExp('<' + name + '\\b([^>]*)>([\\s\\S]*?)</' + name + '>'));
  if (!element) return null;
  const breaks = [...element[2].matchAll(/<brk\b([^>]*?)\/>/g)].map((match) => attributes(match[1], ['id', 'min', 'max', 'man', 'pt']));
  return { ...attributes(element[1], ['count', 'manualBreakCount']), breaks };
}

// The attributes of the list that the text of a tag has, in the order of the list.
function attributes(text, names) {
  const found = {};
  for (const name of names) {
    const match = text.match(new RegExp('\\b' + name + '="([^"]*)"'));
    if (match) found[name] = match[1];
  }
  return found;
}

// x2t with the params XML and environment the app gives it; 257 is xlsx.
function convertToXlsx(input, output, tempDir) {
  const params = path.join(tempDir, 'params.xml');
  writeFileSync(params, '<?xml version="1.0" encoding="utf-8"?>\n'
    + '<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema">\n'
    + '<m_sFileFrom>' + input + '</m_sFileFrom>\n'
    + '<m_sFileTo>' + output + '</m_sFileTo>\n'
    + '<m_nFormatTo>257</m_nFormatTo>\n'
    + '<m_sTempDir>' + tempDir + '</m_sTempDir>\n'
    + '<options>\n<allowPrivateIP>false</allowPrivateIP>\n<allowNetworkRequest>false</allowNetworkRequest>\n</options>\n'
    + '</TaskQueueDataConvert>');
  const env = { ...process.env, APPLICATION_NAME: 'Euro-Office-Lite', LD_LIBRARY_PATH: x2tDir };
  const result = spawnSync(path.join(x2tDir, 'x2t'), [params], { env, encoding: 'utf8' });
  if (result.status !== 0) {
    throw new Error('x2t exited ' + result.status + ': ' + result.stderr + result.stdout);
  }
}

finish();
