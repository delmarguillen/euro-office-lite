// Table formulas must follow the original column through both live edits and
// change replay. A cached SUM alone cannot prove which column it references.
import { openCellEditor } from './sdkjs-cell-test-harness.mjs';
import { makeReport } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2];
const { same, finish } = makeReport();

function openScores() {
  const build = openCellEditor({ sdkjsRoot });
  const data = build(`
    const rows = [
      ['Item', 'Prio - North', 'Points - North', 'Prio - South', 'Points - South', 'Total'],
      ['a', '1', '10', '2', '5'],
      ['b', '2', '20', '1', '6'],
      ['c', '3', '30', '3', '7']
    ];
    rows.forEach((row, r) => {
      row.forEach((v, c) => ws().getCell3(r, c).setValue(v));
    });
    ws().autoFilters.addAutoFilter('TableStyleLight1', new Asc.Range(0, 0, 5, 3), true);
    for (const address of ['F2', 'F3', 'F4']) {
      ws().getRange2(address).setValue(
        '=Table1[[#This Row],[Points - North]]+Table1[[#This Row],[Points - South]]'
      );
    }
    ws().getRange2('A7').setValue('=SUM(Table1[Points - North])');
    ws().getRange2('A8').setValue('=SUM(Table1[Points - South])');
    ws().getRange2('A9').setValue('=SUM(Table1[Total])');
    ws().getRange2('A10').setValue('=SUM(Table1[[Points - North]:[Points - South]])');
    api.asc_nativeGetFile();
  `);
  const run = openCellEditor({ sdkjsRoot, data });
  run(`
    function rename(address, name) {
      AscCommon.History.Create_NewPoint();
      const range = ws().getRange2(address);
      range.setValue(name);
      ws().checkChangeTablesContent(range.bbox);
    }
    // The range operation creates its own history point.
    AscCommon.History.Clear();
    ws().getRange3(0, 1, 3, 4).addCellsShiftRight();
  `);
  return run;
}

function verify(run, label, north = 'Points - North', delta = 0, shifted = true) {
  const headers = shifted ? ['G1', 'I1', 'J1'] : ['C1', 'E1', 'F1'];
  const total = shifted ? 'J2' : 'F2';
  same(label + ' moved headers', run(`
    ${JSON.stringify(headers)}.map(address => ws().getRange2(address).getValue())
  `), [north, 'Points - South', 'Total']);
  same(label + ' references', run(`
    ['A7','A8','A10','${total}'].map(address => ws().getRange2(address).getFormula())
  `), [
    'SUM(Table1[' + north + '])',
    'SUM(Table1[Points - South])',
    'SUM(Table1[[' + north + ']:[Points - South]])',
    'Table1[[#This Row],[' + north + ']]+Table1[[#This Row],[Points - South]]'
  ]);
  same(label + ' recalculated cells', run(`
    ['A7','A8','A9','A10','${total}'].map(address => ws().getRange2(address).getValue())
  `), [60 + delta, 18, 78 + delta, 84 + delta, 15 + delta].map(String));
}

const live = openScores();
verify(live, 'insert four columns');
live("rename('C1', 'Extra')");
verify(live, 'rename newly inserted column');
live("rename('G1', 'Revised')");
verify(live, 'rename referenced column', 'Revised');
live("ws().getRange2('G2').setValue('15')");
verify(live, 'edit moved cell', 'Revised', 5);
const reopened = openCellEditor({ sdkjsRoot, data: live('api.asc_nativeGetFile()') });
verify(reopened, 'reopen', 'Revised', 5);

for (const action of ['redo', 'deserialize']) {
  const run = openScores();
  run(`
    // This headless workbook has no drawing layer.
    api.wb.recalculateDrawingObjects = function () {};
  `);
  if (action === 'deserialize') run('const changes = api.wbModel.SerializeHistory()[0]');
  run('AscCommon.History.Undo()');
  verify(run, action + ' after undo', 'Points - North', 0, false);
  if (action === 'redo') {
    run('AscCommon.History.Redo()');
  } else {
    run('api.wbModel.DeserializeHistory(changes)');
  }
  verify(run, action + ' after insertion');
  run("rename('C1', 'Extra')");
  verify(run, action + ' rename new column');
  run("rename('G1', 'Revised')");
  verify(run, action + ' rename referenced column', 'Revised');
  run("ws().getRange2('G2').setValue('15')");
  verify(run, action + ' edit moved cell', 'Revised', 5);
  const data = run('api.asc_nativeGetFile()');
  verify(openCellEditor({ sdkjsRoot, data }), action + ' reopen', 'Revised', 5);
}
finish();
