// Checks dragging a page break in the page break preview of src/sdkjs, with
// the sdkjs patches applied. A break moves as in Excel: dragged towards the
// start of its page it becomes a manual break there; dragged away, so that the
// page no longer fits the paper, the print scale goes down until it fits;
// dropped on an edge of the printed range it is removed instead of written
// where it would break nothing. A break that was moved is saved as a manual
// break, not as one made by a pivot table.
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
const { check, same, finish } = makeReport();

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
  // The index of the last point: it moves by one for every undoable change.
  function historyPoints() { return AscCommon.History.Index; }
  function select(ref) {
    var range = ws().getRange2(ref).bbox;
    ws().selectionRange.ranges = [range];
    ws().selectionRange.activeCell = new AscCommon.CellBase(range.r1, range.c1);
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
  // The pointer is on the line of the break, in row 6 or in column D, and is
  // released inside the column or row that the break is to come before.
  function onColumnBreak(col) { return { x: columnLeft(col), y: rowTop(5) + 4 }; }
  function onRowBreak(row) { return { x: columnLeft(3) + 5, y: rowTop(row) }; }
  function dragColumnBreak(col, toCol) { return drag(onColumnBreak(col), { x: columnLeft(toCol) + 5, y: rowTop(5) + 4 }); }
  function dragRowBreak(row, toRow) { return drag(onRowBreak(row), { x: columnLeft(3) + 5, y: rowTop(toRow) + 4 }); }
  function undo() { AscCommon.History.Undo(); }
  function redo() { AscCommon.History.Redo(); }
`;

// A fresh editor on a sheet of 24 columns and 120 rows in page break preview,
// or on a saved workbook.
function openEditor(data) {
  const run = openCellEditor({ sdkjsRoot, data, width: 2000, height: 1400 });
  run(HELPERS);
  if (!data) {
    run(`
      fill(120, 24);
      api.asc_SetSheetViewType(Asc.c_oAscESheetViewType.pageBreakPreview);
    `);
  }
  return run;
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

// --- The xlsx that x2t writes from the saved workbook ---
if (x2tDir) {
  checkXlsx(saved);
} else {
  console.log('note: no x2t folder given, the xlsx itself is not written');
}

function checkXlsx(editorBin) {
  const workDir = mkdtempSync(path.join(os.tmpdir(), 'page-break-drag-'));
  const bin = path.join(workDir, 'Editor.bin');
  const xlsx = path.join(workDir, 'saved.xlsx');
  writeFileSync(bin, editorBin);
  convertToXlsx(bin, xlsx, workDir);
  const sheetXml = execFileSync('unzip', ['-p', xlsx, 'xl/worksheets/sheet1.xml'], { encoding: 'utf8' });
  same('xlsx: rowBreaks', breaksOf(sheetXml, 'rowBreaks'), { count: '1', manualBreakCount: '1', breaks: [{ id: '20', max: '16383', man: '1' }] });
  same('xlsx: colBreaks', breaksOf(sheetXml, 'colBreaks'), { count: '1', manualBreakCount: '1', breaks: [{ id: '22', max: '1048575', man: '1' }] });
  const pageSetup = sheetXml.match(/<pageSetup\b[^>]*>/);
  check('xlsx: pageSetup scale', pageSetup !== null && /\bscale="85"/.test(pageSetup[0]), pageSetup ? pageSetup[0] : 'no pageSetup');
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
