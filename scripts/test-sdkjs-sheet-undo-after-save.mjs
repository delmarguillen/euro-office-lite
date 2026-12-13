// Checks that a sheet says it has changes after a save, an undo and a new
// edit, with the sdkjs patches applied. The new edit drops the point the user
// saved, so nothing leads back to the saved file: the sheet has changes until
// the next save, whatever is undone or redone after it. An undo and a redo
// back to the saved point leave it without changes.
//
// The editor is the desktop one, with the app around it
// (scripts/sdkjs-desktop-test-harness.mjs): History is in user save mode,
// Ctrl+S is asc_Save and the answer the bridge gives when the file is written,
// Save as and Export are the asc_DownloadAs of src/editor-patches.js, and the
// autosave of sdkjs hands every change to LocalFileSaveChanges, the recovery
// session of the app. Each step is checked twice, before and after the
// autosave runs: the autosave moves the saved point of History with every
// change and every undo, and a sheet that had changes lost them there. What is
// checked is the question the editor answers the app with
// (Have_Changes(undefined, true)) and the answer the app has kept from
// onDocumentModifiedChanged, which is what a close asks by.
//
// A cell is edited through the model, as scripts/test-sdkjs-page-break-drag.mjs
// does, and a page break is dragged with the gesture of that check. Both make
// one point in History, as typing in a cell does.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-sheet-undo-after-save.mjs [path/to/sdkjs]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { openCellEditor } from './sdkjs-cell-test-harness.mjs';
import { CHANGED, UNCHANGED, installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { makeReport } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const { same, finish } = makeReport();

const HELPERS = `
  api.collaborativeEditing.handlers.add('sendChanges', function () { api._onSaveChanges.apply(api, arguments); });

  // The autosave as the timer of sdkjs runs it, without its waits. The first
  // tick after a save only notes the time, the second sends the changes.
  api.autoSaveGap = 1;
  api.autoSaveGapFast = 0;
  api.intervalWaitAutoSave = 0;
  function autosave() {
    api._autoSave();
    api._autoSave();
  }

  function edit(ref, value) { ws().getRange2(ref).setValue(value); }
  function undo() { api.asc_Undo(); }
  function redo() { api.asc_Redo(); }

  function fill(rows, cols) {
    for (var r = 0; r < rows; r++)
      for (var c = 0; c < cols; c++)
        ws().getRange3(r, c, r, c).setValue('1');
  }
  // Drags the break before column col to before column toCol: press on its
  // line in row 6, move and release inside toCol.
  function dragColumnBreak(col, toCol) {
    refreshPages();
    var from = { x: columnLeft(col), y: rowTop(5) + 4 };
    var target = view().getCursorTypeFromXY(from.x, from.y);
    if (!target || !target.pageBreakSelectionType) return 'no page break under the pointer';
    api.wb._onMoveResizeRangeHandle(from.x, from.y, target);
    api.wb._onMoveResizeRangeHandle(columnLeft(toCol) + 5, from.y, target);
    api.wb._onMoveResizeRangeHandleDone(target.pageBreakSelectionType);
    return target.cursor;
  }
  function columnBreaks() {
    if (!ws().colBreaks) return [];
    return ws().colBreaks.getBreaks().map(function (item) { return item.id; });
  }
`;

let run;
function openEditor() {
  run = openCellEditor({ sdkjsRoot, width: 2000, desktop: true });
  installDesktopApp(run, 'cell');
  run(HELPERS);
}

// Runs the steps of a case in a fresh editor: [what the user does, the code,
// what the sheet says of its changes after it, and after the autosave has run
// when that differs]. null in that place leaves the autosave out: the next
// step comes before it has seen this one.
function checkCase(name, steps, prepare = '') {
  openEditor();
  run(prepare);
  for (const [label, code, expected, autosaved = expected] of steps) {
    run(code);
    same(`${name}: ${label}`, run('modified()'), expected);
    if (autosaved === null) continue;
    run('autosave()');
    same(`${name}: ${label}, autosaved`, run('modified()'), autosaved);
  }
}

checkCase('save, undo, edit', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Ctrl+S again', `save()`, UNCHANGED],
]);
same('save, undo, edit: both Ctrl+S write the file', run('savesAsked()'), 2);
// The fix leaves the recovery session as it was: nothing is sent between
// these batches.
same('save, undo, edit: recovery batches', run('recovery'), ['null/2', '2/0', '0/0', '0/2', '2/0']);

checkCase('save, undo, edit before the autosave', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED, null],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
]);

// A save that fails puts back the saved point History had when it began. The
// edit made before the autosave had moved that point to the one under it,
// which the last undo comes back to.
checkCase('save, undo, edit before the autosave, a save that fails', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED, null],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Ctrl+S that fails', `failedSave()`, CHANGED],
  ['Ctrl+Z after it', `undo()`, CHANGED],
  ['Ctrl+Y', `redo()`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
]);

checkCase('undo two, edit', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['b in B2', `edit('B2', 'b')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['Ctrl+Z again', `undo()`, CHANGED],
  ['c in D5', `edit('D5', 'c')`, CHANGED],
  ['d in D6', `edit('D6', 'd')`, CHANGED],
]);

checkCase('undo one, edit two', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['b in B2', `edit('B2', 'b')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['c in D5', `edit('D5', 'c')`, CHANGED],
  ['d in D6', `edit('D6', 'd')`, CHANGED],
]);

// Nothing was dropped: redo leads back to the saved point.
checkCase('undo, redo', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['b in B2', `edit('B2', 'b')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['Ctrl+Z again', `undo()`, CHANGED],
  ['Ctrl+Y', `redo()`, CHANGED],
  ['Ctrl+Y again', `redo()`, UNCHANGED],
]);

checkCase('save, edit, undo', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
  ['Ctrl+Y', `redo()`, CHANGED],
]);

// No save yet: the first point is the opened file. The sheet editor tells the
// app of an undo with the answer that counts a file never saved as changed
// (SetDocumentModified of cell/api.js), and with the other one once the
// autosave has run: until then a close asks about a sheet as it was opened.
const UNCHANGED_NOT_TOLD = { asked: false, closeAsks: true };
checkCase('edit, undo before any save', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED_NOT_TOLD, UNCHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Ctrl+Z again', `undo()`, UNCHANGED_NOT_TOLD, UNCHANGED],
]);

// Once the saved point is dropped no point is the saved file, and a save
// that fails does not make one of the current point.
checkCase('after the saved point is dropped', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['Ctrl+S that fails', `failedSave()`, CHANGED],
  ['Ctrl+Y', `redo()`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z after the save', `undo()`, CHANGED],
  ['Ctrl+Y after the save', `redo()`, UNCHANGED],
]);

// Save as writes the sheet as it is into the file the window goes on with:
// that point is the saved one from then on.
checkCase('save as', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Save as', `saveAs()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['Ctrl+Y', `redo()`, UNCHANGED],
]);
// Save as moves the point of the user's save only: the recovery session gets
// the change it had not been sent yet.
checkCase('save as before the autosave', [
  ['a in B1', `edit('B1', 'a')`, CHANGED, null],
  ['Save as', `saveAs()`, UNCHANGED],
]);
same('save as before the autosave: recovery batches', run('recovery'), ['null/2']);

// The edit made before the autosave left History asking for a save, whatever
// the point: the Save as is that save.
checkCase('save as after an edit before the autosave', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED, null],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Save as', `saveAs()`, UNCHANGED],
  ['Ctrl+Z after it', `undo()`, CHANGED],
]);

// A Save as that is cancelled and an Export leave the window on its file.
checkCase('save as that is cancelled', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Save as, cancelled', `cancelledSaveAs()`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
]);
checkCase('export', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Export with no changes', `exportCopy()`, UNCHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Export', `exportCopy()`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
]);
checkCase('save as after the saved point is dropped', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Save as, cancelled', `cancelledSaveAs()`, CHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['Save as', `saveAs()`, UNCHANGED],
  ['Ctrl+Y', `redo()`, CHANGED],
]);

// The autosave at rest sends nothing. An edit that moves the point of the
// user's save down, one made before the autosave has seen the undo under that
// save, leaves History asking for a save (ForceSave): the autosave then sends
// an empty batch at every tick until the next Ctrl+S. With the saved point
// already dropped there is none to move, and such an edit sends its changes
// once; before the fix the empty batches followed it too.
function checkRecovery(name, code, batches) {
  const seen = run('recovery.length');
  run(code);
  same(`autosave at rest: ${name}`, run('recovery').slice(seen), batches);
}
const REST = `autosave(); autosave(); autosave();`;
openEditor();
checkRecovery('after a save', `edit('B1', 'a'); autosave(); save(); ${REST}`, ['null/2', '2/0']);
checkRecovery('after an edit the autosave saw the undo of', `undo(); autosave(); edit('D5', 'b'); ${REST}`, ['0/0', '0/2']);
checkRecovery('after an edit before the autosave, the saved point dropped', `undo(); edit('D6', 'c'); ${REST}`, ['0/2']);
checkRecovery('after an edit before the autosave that drops the saved point', `save(); autosave(); undo(); edit('D7', 'd'); ${REST}`,
  ['2/0', '0/2', '2/0', '2/0']);
same('autosave at rest: the sheet has changes', run('modified()'), CHANGED);
checkRecovery('after the next save', `save(); ${REST}`, ['2/0']);
same('autosave at rest: the sheet is saved', run('modified()'), UNCHANGED);

// The page break preview: 24 columns of 64 px, so an A4 page ends before K.
// The sheet is filled and saved first, as a file that was opened.
checkCase(
  'page break preview',
  [
    ['break before K dragged to H', `dragColumnBreak(10, 7)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['break before K dragged to F', `dragColumnBreak(10, 5)`, CHANGED],
    ['Ctrl+S again', `save()`, UNCHANGED],
  ],
  `fill(20, 24); api.asc_SetSheetViewType(Asc.c_oAscESheetViewType.pageBreakPreview); autosave(); save(); autosave();`,
);
same('page break preview: the break that is saved', run('columnBreaks()'), [5]);

finish();
