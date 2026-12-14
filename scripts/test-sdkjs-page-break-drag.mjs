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
// A sheet fitted to a number of pages ("fit to", fitToWidth and fitToHeight)
// leaves out the manual breaks of the fitted direction and computes its scale.
// A drag that "fit to" stands in the way of turns it into a set scale, the one
// in use, and then moves as above: a break written in a fitted direction, and
// a page that needs a lower scale. Any other drag leaves "fit to" as it is. It
// is one history point: undo gives back "fit to", the scale and the breaks.
// "Fit to" computes its scale again once undo has put it back, another one at
// another zoom: redo sets the scale of the drag again, so the sheet is the one
// that was saved after the drag and says so.
//
// A gesture that changes nothing leaves the history as it is: no point more,
// and what was undone before it can still be redone. Where two breaks cross,
// the pointer is on a corner of the pages around and on no break to drag. On
// the first side of a page, with the page before it scrolled out of view, the
// break is not the one that page ends at, and nothing is moved.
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
import { CHANGED, UNCHANGED, installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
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
  // The same, how many points there are and whether one can be redone: a
  // gesture that changes nothing leaves the three as they are.
  function historyState() {
    return { index: AscCommon.History.Index, points: AscCommon.History.Points.length, canRedo: AscCommon.History.Can_Redo() };
  }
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
  // Where the break before a column crosses the one before a row, and a point
  // some px to the right of it and under it.
  function onCrossing(col, row) { return { x: columnLeft(col), y: rowTop(row) }; }
  function offCrossing(col, row, right, down) { return { x: columnLeft(col) + right, y: rowTop(row) + down }; }
  // Scrolls the sheet so that the column and the row are the first ones shown.
  function scrollTo(col, row) {
    view().scrollHorizontal(col - view().visibleRange.c1);
    view().scrollVertical(row - view().visibleRange.r1);
  }
  function zoom(factor) { api.asc_setZoom(factor); }
  function undo() { AscCommon.History.Undo(); }
  function redo() { AscCommon.History.Redo(); }
  // "Fit to": the pages across and down the sheet is fitted to, 0 for any number.
  function fitTo() {
    var setup = ws().PagePrintOptions.asc_getPageSetup();
    return [setup.asc_getFitToWidth(), setup.asc_getFitToHeight()];
  }
  // "Fit to" as it is saved, in the words of the xlsx: fitToPage turns it on.
  function savedFitTo() {
    var setup = ws().PagePrintOptions.asc_getPageSetup();
    var isOn = !!(ws().sheetPr && ws().sheetPr.FitToPage);
    return { fitToPage: isOn ? '1' : '0', fitToWidth: String(setup.fitToWidth), fitToHeight: String(setup.fitToHeight) };
  }
  function fitLayout() { return { fitTo: fitTo(), scale: scale(), cols: ids(ws().colBreaks), rows: ids(ws().rowBreaks), pages: pageNames() }; }
  // The app repaints at every change of the page setup, and painting computes
  // the pages and, with "fit to", the scale.
  function repaintAsTheApp() {
    view().draw = function (lockDraw) {
      if (!lockDraw && !this.pagesModeData) this.pagesModeData = this._getPagesModeData();
    };
  }
  // What the layout tab shows: it reads "fit to" and the scale when the editor
  // tells it to (asc_onUpdateDocumentProps).
  var layoutTab = null;
  function watchLayoutTab() {
    api.asc_registerCallback('asc_onUpdateDocumentProps', function () {
      var setup = api.asc_getPageOptions(api.asc_getActiveWorksheetIndex()).asc_getPageSetup();
      layoutTab = [setup.asc_getFitToWidth(), setup.asc_getFitToHeight(), setup.asc_getScale()];
    });
  }
`;

// A fresh editor on a sheet of 24 columns and 120 rows (or of the size given)
// in page break preview, or on a saved workbook.
function openEditor(data, { rows = 120, cols = 24, width = 2000, height = 1400 } = {}) {
  const run = openCellEditor({ sdkjsRoot, data, width, height });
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

// A sheet in page break preview fitted to a number of pages across and down,
// with the layout tab listening and the repaints of the app.
function openFitToEditor(across, down, size) {
  const run = openEditor(null, size);
  run(`
    repaintAsTheApp();
    watchLayoutTab();
    api.asc_SetPrintScale(${across}, ${down}, 100);
  `);
  return run;
}

// The gesture gives the "fit to", scale, breaks and pages expected in one
// history point, undo the ones before it, redo the expected ones again, and
// the layout tab shows each.
function checkFitToGesture(label, gesture, before, after) {
  same(label + ': before', run('fitLayout()'), before);
  run('var pointsBefore = historyPoints(); ' + gesture);
  same(label, run('fitLayout()'), after);
  same(label + ': one history point', run('historyPoints() - pointsBefore'), 1);
  same(label + ': the layout tab shows it', run('layoutTab'), [...after.fitTo, after.scale]);
  run('undo()');
  same(label + ', undo', run('fitLayout()'), before);
  same(label + ', undo: the layout tab shows it', run('layoutTab'), [...before.fitTo, before.scale]);
  run('redo()');
  same(label + ', redo', run('fitLayout()'), after);
  same(label + ', redo: the layout tab shows it', run('layoutTab'), [...after.fitTo, after.scale]);
}

// What the drag helper answers where the pointer is on no page break.
const NO_BREAK = 'no page break under the pointer';

// The gesture finds the cursor expected (or no break) under the pointer,
// changes nothing and leaves the history as it is: no point more, and the
// gesture undone before it can still be redone and gives its layout.
function checkNoChange(label, gesture, cursor, layout, undone) {
  run(undone.gesture + '; undo();');
  run('var historyBefore = historyState(); var underPointer = ' + gesture + ';');
  const history = { ...run('historyBefore'), canRedo: true };
  same(label, run('[underPointer, fitLayout(), historyState()]'), [cursor, layout, history]);
  run('redo()');
  same(label + ': redo gives the gesture undone before it', run('fitLayout()'), undone.layout);
  run('undo()');
}

// A break as breakList gives it. A break of a sheet that prints no range has
// no min: it is for every row or column up to max.
function brk(id, min, max, man = true, pt = null) {
  return { id, min, max, man, pt };
}

// A workbook written with BinaryFileWriter has the breaks and scale expected
// when opened again, and the "fit to" of xlsx.fitTo and the pages of
// xlsx.layout when they are given. It is kept for the xlsx check at the end.
const xlsxChecks = [];
function checkSaved(label, expected, xlsx) {
  const bin = run('api.asc_nativeGetFile()');
  same(label + ': before saving', run('saved()'), expected);
  if (xlsx.fitTo) same(label + ': "fit to" before saving', run('savedFitTo()'), xlsx.fitTo);
  const reopen = openEditor(bin);
  same(label + ': saved and opened again', reopen('saved()'), expected);
  if (xlsx.fitTo) same(label + ': saved and opened again, the same "fit to"', reopen('savedFitTo()'), xlsx.fitTo);
  if (xlsx.layout) same(label + ': saved and opened again, the same pages', reopen('fitLayout()'), xlsx.layout);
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

// --- "Fit to" in the direction of the break: a set scale, the one in use ---
// A sheet of 10 columns and 200 rows fitted to one page across and three down:
// the scale that fits is 96 %, with 67 rows to a page. The pages do not break at
// the breaks of rows nor of columns.
const tall = { rows: 200, cols: 10, height: 3400 };
const fitted1x3 = { fitTo: [1, 3], scale: 96, cols: [], rows: [], pages: ['A1:J67', 'A68:J134', 'A135:J200'] };
const fitTo1x3Xlsx = { fitToPage: '1', fitToWidth: '1', fitToHeight: '3' };
const fitToOffXlsx = { fitToPage: '0', fitToWidth: '0', fitToHeight: '0' };
run = openFitToEditor(1, 3, tall);
same('fit to 1 x 3: the pages', run('fitLayout()'), fitted1x3);
checkSaved('fit to 1 x 3, nothing dragged', { cols: [], rows: [], scale: 96 }, {
  rowBreaks: null,
  colBreaks: null,
  scale: '96',
  fitTo: fitTo1x3Xlsx,
});
same('fit to 1 x 3, saved: "fit to" is as it was', run('fitLayout()'), fitted1x3);
same('fit to 1 x 3: the resize cursor is on the row break', run('var pointsBefore = historyPoints(); drag(onRowBreak(67), null)'), 'ns-resize');
same('fit to 1 x 3: press and release without moving: nothing changes', run('[fitLayout(), historyPoints() - pointsBefore]'), [fitted1x3, 0]);
const draggedUp = { fitTo: [0, 0], scale: 96, cols: [], rows: [40], pages: ['A1:J40', 'A41:J107', 'A108:J174', 'A175:J200'] };
const rowDraggedUp = { gesture: 'dragRowBreak(67, 40)', layout: draggedUp };
checkNoChange('fit to 1 x 3: row break dragged to the first row: nothing changes', 'dragRowBreak(67, 0)', 'ns-resize', fitted1x3, rowDraggedUp);

checkFitToGesture('fit to 1 x 3: row break dragged up: a break there at the scale in use', 'dragRowBreak(67, 40)', fitted1x3, draggedUp);
checkSaved('fit to 1 x 3, row break dragged up', { cols: [], rows: [brk(40, null, 16383)], scale: 96 }, {
  rowBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '40', max: '16383', man: '1' }] },
  colBreaks: null,
  scale: '96',
  fitTo: fitToOffXlsx,
  layout: draggedUp,
});
run('undo()');
checkFitToGesture('fit to 1 x 3: row break dragged down: a break there, the scale at which the page fits', 'dragRowBreak(67, 80)', fitted1x3, {
  fitTo: [0, 0],
  scale: 81,
  cols: [],
  rows: [80],
  pages: ['A1:J80', 'A81:J160', 'A161:J200'],
});
run('undo()');
// The page before the break starts at row 68: to row 200 it is 133 rows.
checkFitToGesture('fit to 1 x 3: row break dragged past the last row: no break, the scale at which the page fits', 'dragRowBreak(134, 203)', fitted1x3, {
  fitTo: [0, 0],
  scale: 48,
  cols: [],
  rows: [],
  pages: ['A1:J135', 'A136:J200'],
});

// A break before row 31 made before the sheet was fitted: the pages leave it
// out, and a drag to the first row does not remove it.
run = openEditor(null, tall);
run(`
  insertBreak('A31');
  repaintAsTheApp();
  api.asc_SetPrintScale(1, 3, 100);
`);
const fittedWithBreak = { ...fitted1x3, rows: [30] };
same('fit to 1 x 3 over a break: the pages leave it out', run('fitLayout()'), fittedWithBreak);
checkNoChange('fit to 1 x 3 over a break: row break dragged to the first row: nothing changes', 'dragRowBreak(67, 0)', 'ns-resize', fittedWithBreak, {
  gesture: 'dragRowBreak(67, 40)',
  layout: { fitTo: [0, 0], scale: 96, cols: [], rows: [30, 40], pages: ['A1:J30', 'A31:J40', 'A41:J107', 'A108:J174', 'A175:J200'] },
});

// 24 columns and 40 rows fitted to two pages across and one down: 82 %, with
// 12 columns to a page.
const wide = { rows: 40, cols: 24 };
const fitted2x1 = { fitTo: [2, 1], scale: 82, cols: [], rows: [], pages: ['A1:L40', 'M1:X40'] };
run = openFitToEditor(2, 1, wide);
checkFitToGesture('fit to 2 x 1: column break dragged left: a break there at the scale in use', 'dragColumnBreak(12, 8)', fitted2x1, {
  fitTo: [0, 0],
  scale: 82,
  cols: [8],
  rows: [],
  pages: ['A1:H40', 'I1:T40', 'U1:X40'],
});
run('undo()');
checkFitToGesture('fit to 2 x 1: column break dragged right: a break there, the scale at which the page fits', 'dragColumnBreak(12, 15)', fitted2x1, {
  fitTo: [0, 0],
  scale: 68,
  cols: [15],
  rows: [],
  pages: ['A1:O40', 'P1:X40'],
});
checkSaved('fit to 2 x 1, column break dragged right', { cols: [brk(15, null, 1048575)], rows: [], scale: 68 }, {
  rowBreaks: null,
  colBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '15', max: '1048575', man: '1' }] },
  scale: '68',
  fitTo: fitToOffXlsx,
  layout: { fitTo: [0, 0], scale: 68, cols: [15], rows: [], pages: ['A1:O40', 'P1:X40'] },
});

// A printed range fitted to one page across and two down: the break is for the
// columns of the range.
run = openEditor(null, { rows: 150, cols: 10, height: 2600 });
run(`
  select('A1:J150');
  api.asc_ChangePrintArea(Asc.c_oAscChangePrintAreaType.set);
  repaintAsTheApp();
  watchLayoutTab();
  api.asc_SetPrintScale(1, 2, 100);
`);
checkFitToGesture('print area fitted to 1 x 2: row break dragged up: a break there at the scale in use', 'dragRowBreak(75, 50)', {
  fitTo: [1, 2],
  scale: 86,
  cols: [],
  rows: [],
  pages: ['A1:J75', 'A76:J150'],
}, {
  fitTo: [0, 0],
  scale: 86,
  cols: [],
  rows: [50],
  pages: ['A1:J50', 'A51:J125', 'A126:J150'],
});
same('print area fitted to 1 x 2: the break is for the columns of the area', run('breakList(ws().rowBreaks)'), [brk(50, 0, 9)]);

// --- "Fit to" in the other direction only: it stays until the scale has to go down ---
// One page across and any number down: the scale is the one the columns need,
// and the pages break at the breaks of rows.
const fitted1x0 = { fitTo: [1, 0], scale: 99, cols: [], rows: [], pages: ['A1:J65', 'A66:J130', 'A131:J195', 'A196:J200'] };
const fitted1x0Up = { fitTo: [1, 0], scale: 99, cols: [], rows: [40], pages: ['A1:J40', 'A41:J105', 'A106:J170', 'A171:J200'] };
run = openFitToEditor(1, 0, tall);
checkFitToGesture('fit to 1 across: row break dragged up: a break there, "fit to" stays', 'dragRowBreak(65, 40)', fitted1x0, fitted1x0Up);
checkFitToGesture('fit to 1 across: manual row break dragged down on a page with room: it moves, "fit to" stays', 'dragRowBreak(40, 50)', fitted1x0Up, {
  fitTo: [1, 0],
  scale: 99,
  cols: [],
  rows: [50],
  pages: ['A1:J50', 'A51:J115', 'A116:J180', 'A181:J200'],
});
checkFitToGesture('fit to 1 across: manual row break dragged to the first row: it is removed, "fit to" stays', 'dragRowBreak(50, 0)', {
  fitTo: [1, 0],
  scale: 99,
  cols: [],
  rows: [50],
  pages: ['A1:J50', 'A51:J115', 'A116:J180', 'A181:J200'],
}, fitted1x0);
checkFitToGesture('fit to 1 across: row break dragged down past what fits: a break there, the scale at which the page fits', 'dragRowBreak(65, 80)', fitted1x0, {
  fitTo: [0, 0],
  scale: 81,
  cols: [],
  rows: [80],
  pages: ['A1:J80', 'A81:J160', 'A161:J200'],
});
run('undo()');
// A break before row 198 splits the last page, rows 196 to 200: dragged past
// the last row it is removed and the page fits as it is.
run(`insertBreak('A198');`);
checkFitToGesture('fit to 1 across: manual row break dragged past the last row, the page fits: it is removed, "fit to" stays', 'dragRowBreak(197, 203)', {
  fitTo: [1, 0],
  scale: 99,
  cols: [],
  rows: [197],
  pages: ['A1:J65', 'A66:J130', 'A131:J195', 'A196:J197', 'A198:J200'],
}, fitted1x0);

// Any number of pages across and one down: the same for a column break.
const fitted0x1 = { fitTo: [0, 1], scale: 100, cols: [], rows: [], pages: ['A1:J40', 'K1:T40', 'U1:X40'] };
run = openFitToEditor(0, 1, wide);
checkFitToGesture('fit to 1 down: column break dragged left: a break there, "fit to" stays', 'dragColumnBreak(10, 7)', fitted0x1, {
  fitTo: [0, 1],
  scale: 100,
  cols: [7],
  rows: [],
  pages: ['A1:G40', 'H1:Q40', 'R1:X40'],
});
run('undo()');
checkFitToGesture('fit to 1 down: column break dragged right past what fits: a break there, the scale at which the page fits', 'dragColumnBreak(10, 13)', fitted0x1, {
  fitTo: [0, 0],
  scale: 79,
  cols: [13],
  rows: [],
  pages: ['A1:M40', 'N1:X40'],
});

// --- "Fit to" and a page that fits the paper at no scale ---
// The wide columns again, fitted to fifteen pages across: dropped past the last
// column there is no break to write and no scale to lower, so "fit to" stays.
// Dropped inside, the break is written: "fit to" is off and the scale stays.
run = openEditor(null, { rows: 40, cols: 24, width: 9000 });
run(`
  ws().setColWidth(85, 10, 23);
  view().changeWorksheet('update', { reinitRanges: true });
  repaintAsTheApp();
  watchLayoutTab();
  api.asc_SetPrintScale(15, 1, 100);
`);
const fittedWide = { fitTo: [15, 1], scale: 100, cols: [], rows: [], pages: widePages };
const wideDragged = { fitTo: [0, 0], scale: 100, cols: [22], rows: [], pages: widePages };
const wideBreakDragged = { gesture: 'dragColumnBreak(11, 22)', layout: wideDragged };
same('wide columns fitted to 15 x 1: the pages', run('fitLayout()'), fittedWide);
checkNoChange('wide columns fitted to 15 x 1: break dragged past the last column: nothing changes', 'dragColumnBreak(11, 25)', 'ew-resize', fittedWide, wideBreakDragged);
checkFitToGesture('wide columns fitted to 15 x 1: break dragged right past what fits at any scale: a break there, the scale stays', 'dragColumnBreak(11, 22)', fittedWide, wideDragged);

// A break before P made before the sheet was fitted: the pages leave it out,
// and a drag past the last column does not remove it.
run = openEditor(null, { rows: 40, cols: 24, width: 9000 });
run(`
  ws().setColWidth(85, 10, 23);
  view().changeWorksheet('update', { reinitRanges: true });
  insertBreak('P1');
  repaintAsTheApp();
  api.asc_SetPrintScale(15, 1, 100);
`);
checkNoChange('wide columns fitted to 15 x 1 over a break: break dragged past the last column: nothing changes', 'dragColumnBreak(11, 25)', 'ew-resize', { ...fittedWide, cols: [15] }, wideBreakDragged);

// --- Where two breaks cross: no break to drag ---
// 20 columns and 200 rows fitted to two pages across and three down: 96 %, with
// breaks before K, before row 68 and before row 135. The break before K is
// dragged when pressed 4 px under a crossing, and the one before row 68 when
// pressed 5 px to its right.
const grid = { rows: 200, cols: 20, height: 3400 };
const fitted2x3 = { fitTo: [2, 3], scale: 96, cols: [], rows: [], pages: ['A1:J67', 'K1:T67', 'A68:J134', 'K68:T134', 'A135:J200', 'K135:T200'] };
const columnNextToCrossing = {
  gesture: '(scrollTo(0, 0), dragColumnBreak(10, 7, 67))',
  layout: { fitTo: [0, 0], scale: 96, cols: [7], rows: [], pages: ['A1:G67', 'H1:Q67', 'R1:T67', 'A68:G134', 'H68:Q134', 'R68:T134', 'A135:G200', 'H135:Q200', 'R135:T200'] },
};
const rowNextToCrossing = {
  gesture: '(scrollTo(0, 0), drag(offCrossing(10, 67, 5, 0), offCrossing(10, 40, 5, 4)))',
  layout: { fitTo: [0, 0], scale: 96, cols: [], rows: [40], pages: ['A1:J40', 'K1:T40', 'A41:J107', 'K41:T107', 'A108:J174', 'K108:T174', 'A175:J200', 'K175:T200'] },
};
run = openFitToEditor(2, 3, grid);
checkFitToGesture('fit to 2 x 3: column break pressed next to a crossing and dragged left: a break there', columnNextToCrossing.gesture, fitted2x3, columnNextToCrossing.layout);
run('undo()');
checkFitToGesture('fit to 2 x 3: row break pressed next to a crossing and dragged up: a break there', rowNextToCrossing.gesture, fitted2x3, rowNextToCrossing.layout);
run('undo()');
const fromCrossing = [
  ['pressed and moved one px', 'offCrossing(10, 67, 1, 1)'],
  ['dragged down to row 81', 'offCrossing(10, 80, 0, 4)'],
  ['dragged up to row 41', 'offCrossing(10, 40, 0, 4)'],
  ['dragged right to column N', 'offCrossing(13, 67, 5, 0)'],
  ['dragged left to column H', 'offCrossing(7, 67, 5, 0)'],
];
for (const [moved, to] of fromCrossing) {
  checkNoChange(`fit to 2 x 3: crossing of two breaks ${moved}: no break there, nothing changes`, `drag(onCrossing(10, 67), ${to})`, NO_BREAK, fitted2x3, columnNextToCrossing);
}
checkNoChange('fit to 2 x 3: the lower crossing pressed and moved one px: no break there, nothing changes', 'drag(onCrossing(10, 134), offCrossing(10, 134, 1, 1))', NO_BREAK, fitted2x3, rowNextToCrossing);

// Scrolled to row 68, the break before it is on the top edge of what is shown
// and the pages over it are out of view. Just under that edge the pointer is
// on the top corner of a page, and then on its top side: the break there is
// not the one that page ends at. An undo scrolls back to the selection, so
// each gesture scrolls first.
const underTopEdge = [
  ['top corner of a page pressed and moved one px: no break there', 'drag(offCrossing(10, 67, 0, 1), offCrossing(10, 67, 1, 2))', NO_BREAK],
  ['top corner of a page dragged down to row 101: no break there', 'drag(offCrossing(10, 67, 0, 1), offCrossing(10, 100, 1, 4))', NO_BREAK],
  ['top side of a page pressed and moved one px', 'drag(offCrossing(3, 67, 5, 1), offCrossing(3, 67, 5, 2))', 'ns-resize'],
  ['top side of a page dragged down to row 101', 'drag(offCrossing(3, 67, 5, 1), offCrossing(3, 100, 5, 4))', 'ns-resize'],
];
same('fit to 2 x 3, scrolled to row 68: the first column and row shown', run('scrollTo(0, 67), [view().visibleRange.c1, view().visibleRange.r1]'), [0, 67]);
for (const [pressed, gesture, cursor] of underTopEdge) {
  checkNoChange(`fit to 2 x 3, scrolled to row 68: ${pressed}, nothing changes`, `(scrollTo(0, 67), ${gesture})`, cursor, fitted2x3, columnNextToCrossing);
}
// Scrolled to column K: the same for the left side of a page.
const besideLeftEdge = [
  ['left side of a page pressed and moved one px', 'drag(offCrossing(10, 30, 1, 4), offCrossing(10, 30, 2, 4))'],
  ['left side of a page dragged right to column N', 'drag(offCrossing(10, 30, 1, 4), offCrossing(13, 30, 5, 4))'],
];
same('fit to 2 x 3, scrolled to column K: the first column and row shown', run('scrollTo(10, 0), [view().visibleRange.c1, view().visibleRange.r1]'), [10, 0]);
for (const [pressed, gesture] of besideLeftEdge) {
  checkNoChange(`fit to 2 x 3, scrolled to column K: ${pressed}, nothing changes`, `(scrollTo(10, 0), ${gesture})`, 'ew-resize', fitted2x3, rowNextToCrossing);
}

// The same sheet with no "fit to": at 100 % the breaks are before K and before
// rows 66, 131 and 196.
const gridPages = ['A1:J65', 'K1:T65', 'A66:J130', 'K66:T130', 'A131:J195', 'K131:T195', 'A196:J200', 'K196:T200'];
const notFitted = { fitTo: [0, 0], scale: 100, cols: [], rows: [], pages: gridPages };
const columnDragged = {
  gesture: 'dragColumnBreak(10, 7, 65)',
  layout: { fitTo: [0, 0], scale: 100, cols: [7], rows: [], pages: ['A1:G65', 'H1:Q65', 'R1:T65', 'A66:G130', 'H66:Q130', 'R66:T130', 'A131:G195', 'H131:Q195', 'R131:T195', 'A196:G200', 'H196:Q200', 'R196:T200'] },
};
run = openEditor(null, grid);
run('repaintAsTheApp();');
checkNoChange('crossing of two breaks pressed and moved one px: no break there, nothing changes', 'drag(onCrossing(10, 65), offCrossing(10, 65, 1, 1))', NO_BREAK, notFitted, columnDragged);
checkNoChange('crossing of two breaks dragged down to row 81: no break there, nothing changes', 'drag(onCrossing(10, 65), offCrossing(10, 80, 0, 4))', NO_BREAK, notFitted, columnDragged);

// --- Undo and redo at another zoom: redo gives the sheet that was saved ---
// The desktop editor with the app around it
// (scripts/sdkjs-desktop-test-harness.mjs), for Ctrl+S, Ctrl+Z, Ctrl+Y and the
// autosave. 21 columns and 40 rows fitted to two pages across and one down:
// "fit to" computes 94 % at a zoom of 100 % and 93 % at one of 25 %.
run = openCellEditor({ sdkjsRoot, width: 2000, height: 1400, desktop: true });
installDesktopApp(run, 'cell');
run(HELPERS);
run(`
  api.collaborativeEditing.handlers.add('sendChanges', function () { api._onSaveChanges.apply(api, arguments); });
  // The autosave as the timer of sdkjs runs it, without its waits.
  api.autoSaveGap = 1;
  api.autoSaveGapFast = 0;
  api.intervalWaitAutoSave = 0;
  function autosave() {
    api._autoSave();
    api._autoSave();
  }
  fill(40, 21);
  api.asc_SetSheetViewType(Asc.c_oAscESheetViewType.pageBreakPreview);
  repaintAsTheApp();
  watchLayoutTab();
  api.asc_SetPrintScale(2, 1, 100);
`);
const fittedAt100 = { fitTo: [2, 1], scale: 94, cols: [], rows: [], pages: ['A1:J40', 'K1:T40', 'U1:U40'] };
const fittedAt25 = { fitTo: [2, 1], scale: 93, cols: [], rows: [], pages: ['A1:K40', 'L1:U40'] };
const draggedAt100 = { fitTo: [0, 0], scale: 94, cols: [8], rows: [], pages: ['A1:H40', 'I1:R40', 'S1:U40'] };
same('fit to 2 x 1, zoom: the pages', run('fitLayout()'), fittedAt100);
run('dragColumnBreak(10, 8); save();');
same('fit to 2 x 1, zoom: column break dragged left and saved', run('[fitLayout(), modified()]'), [draggedAt100, UNCHANGED]);
const savedAfterDrag = run('api.asc_nativeGetFile()');
run('zoom(0.25); api.asc_Undo();');
same('fit to 2 x 1, zoom: undo at 25 %: "fit to" is back with the scale it computes there', run('[fitLayout(), modified()]'), [fittedAt25, CHANGED]);
same('fit to 2 x 1, zoom: undo at 25 %: the layout tab shows it', run('layoutTab'), [...fittedAt25.fitTo, fittedAt25.scale]);
same('fit to 2 x 1, zoom: undo at 25 %: the pages computed again leave the redo', run('historyState().canRedo'), true);
run('autosave(); api.asc_Redo(); zoom(1);');
same('fit to 2 x 1, zoom: redo: the sheet that was saved, and it says so', run('[fitLayout(), modified(), api.asc_isDocumentModified()]'), [draggedAt100, UNCHANGED, false]);
same('fit to 2 x 1, zoom: redo: the layout tab shows it', run('layoutTab'), [...draggedAt100.fitTo, draggedAt100.scale]);
run('autosave()');
same('fit to 2 x 1, zoom: redo, autosaved: the same', run('[fitLayout(), modified()]'), [draggedAt100, UNCHANGED]);
same('fit to 2 x 1, zoom: the file that was saved has that sheet', openEditor(savedAfterDrag)('fitLayout()'), draggedAt100);
same('fit to 2 x 1, zoom: what the app was asked to write', run('takeSaveFaults()'), []);
checkSaved('fit to 2 x 1, undone and redone at another zoom', { cols: [brk(8, null, 1048575)], rows: [], scale: 94 }, {
  rowBreaks: null,
  colBreaks: { count: '1', manualBreakCount: '1', breaks: [{ id: '8', max: '1048575', man: '1' }] },
  scale: '94',
  fitTo: fitToOffXlsx,
  layout: draggedAt100,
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

function checkXlsx({ label, bin, rowBreaks, colBreaks, scale, fitTo }) {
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
  if (fitTo) same('xlsx, ' + label + ': "fit to"', fitToOf(sheetXml), fitTo);
}

// "Fit to" as the xlsx has it: fitToPage of sheetPr/pageSetUpPr, which turns it
// on, and the pages across and down of pageSetup.
function fitToOf(sheetXml) {
  const sheetPr = sheetXml.match(/<sheetPr\b[\s\S]*?<\/sheetPr>/);
  const pageSetUpPr = sheetPr && sheetPr[0].match(/<pageSetUpPr\b[^>]*>/);
  const pageSetup = sheetXml.match(/<pageSetup\b[^>]*>/);
  return {
    ...attributes(pageSetUpPr ? pageSetUpPr[0] : '', ['fitToPage']),
    ...attributes(pageSetup ? pageSetup[0] : '', ['fitToWidth', 'fitToHeight']),
  };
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
