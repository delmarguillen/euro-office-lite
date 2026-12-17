// An imported table can spell out headerRowCount="1" or leave it implicit.
// Drive both representations through the editor's binary reader, edit a
// precedent and check that the first data row still means the same thing.
import { openCellEditor } from './sdkjs-cell-test-harness.mjs';
import { makeReport } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2];
const { same, finish } = makeReport();

function makeBook(count) {
  const run = openCellEditor({ sdkjsRoot });
  return run(`
    const rows = [['Name', 'A', 'B'], ['x', '1', 'p'], ['y', '2', 'q'], ['z', '3', 'r']];
    rows.forEach((row, r) => {
      row.forEach((value, c) => ws().getCell3(r, c).setValue(value));
    });
    ws().autoFilters.addAutoFilter('TableStyleLight1', new Asc.Range(0, 0, 2, 3), true);
    ws().TableParts[0].HeaderRowCount = ${count};
    api.asc_nativeGetFile();
  `);
}

function verify(run, count, stage, first) {
  const label = 'headerRowCount=' + count + ' ' + stage;
  const hasHeader = count !== 0;
  same(label + ' metadata', run('ws().TableParts[0].HeaderRowCount'), count);
  same(label + ' header range', run(`
    (() => {
      const table = ws().TableParts[0];
      const range = table.getTableRangeForFormula({
        param: AscCommon.FormulaTablePartInfo.headers,
        toRef: true
      });
      return range ? [range.r1, range.r2] : null;
    })()
  `), hasHeader ? [0, 0] : null);
  same(label + ' first row by column', run(`
    ['F1', 'G1'].map(address => ws().getRange2(address).getValue())
  `), hasHeader ? [first, 'p'] : ['A', 'B']);
  same(label + ' data, row count, whole table and second row', run(`
    ['F2', 'F3', 'F4', 'F5', 'G5'].map(address => ws().getRange2(address).getValue())
  `), hasHeader ? [first, '3', 'A', '2', 'q'] : ['A', '4', 'A', first, 'p']);
}

for (const count of [null, 1, 0]) {
  const run = openCellEditor({ sdkjsRoot, data: makeBook(count) });
  run(`
    ws().getRange2('F1').setValue('=INDEX(Table1[A],1)');
    ws().getRange2('G1').setValue('=INDEX(Table1[B],1)');
    ws().getRange2('F2').setValue('=INDEX(Table1[#Data],1,2)');
    ws().getRange2('F3').setValue('=ROWS(Table1[A])');
    ws().getRange2('F4').setValue('=INDEX(Table1[#All],1,2)');
    ws().getRange2('F5').setValue('=INDEX(Table1[A],2)');
    ws().getRange2('G5').setValue('=INDEX(Table1[B],2)');
  `);
  verify(run, count, 'opened', '1');
  run("ws().getRange2('B2').setValue('9')");
  verify(run, count, 'edited', '9');
  const data = run('api.asc_nativeGetFile()');
  const reopened = openCellEditor({ sdkjsRoot, data });
  verify(reopened, count, 'reopened', '9');
  reopened("ws().getRange2('B2').setValue('8')");
  verify(reopened, count, 'edited again', '8');

  if (count !== 0) {
    const header = reopened(`
      (() => {
        const cell = ws().getRange2('H1');
        try {
          cell.setValue('=INDEX(Table1[#Headers],1,2)');
          return cell.getValue();
        } catch (error) {
          return error.message;
        }
      })()
    `);
    same('headerRowCount=' + count + ' #Headers', header, 'A');
  }
}

finish();
