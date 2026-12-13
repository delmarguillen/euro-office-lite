// Checks that a sheet says it has changes after a save, an undo and a new
// edit, with the sdkjs patches applied. The new edit drops the point the user
// saved, so nothing leads back to the saved file: the sheet has changes until
// the next save, whatever is undone or redone after it. An undo and a redo
// back to the saved point leave it without changes.
//
// The editor is the desktop one, as in the app: History is in user save mode
// (src/bridge.js sets it after opening), Ctrl+S is asc_Save and the answer the
// bridge gives when the file is written, and the autosave of sdkjs hands every
// change to LocalFileSaveChanges, the recovery session of the app. Each step is
// checked twice, before and after the autosave runs: the autosave moves the
// saved point of History with every change and every undo, and a sheet that
// had changes lost them there.
//
// A cell is edited through the model, as scripts/test-sdkjs-page-break-drag.mjs
// does, and a page break is dragged with the gesture of that check. Both make
// one point in History, as typing in a cell does.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-sheet-undo-after-save.mjs [path/to/sdkjs]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { openCellEditor } from './sdkjs-cell-test-harness.mjs';
import { makeReport } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const { same, finish } = makeReport();

const HELPERS = `
  // What the app receives for its recovery session.
  var recovery = [];
  window.AscDesktopEditor = {
    LocalFileSaveChanges: function (changes, deleteIndex, count) { recovery.push(deleteIndex + '/' + count); },
    LocalFileSave: function () {},
    LocalFileGetOpenChangesCount: function () { return 0; },
    LocalFileGetSaved: function () { return true; },
    LocalFileGetSourcePath: function () { return '/book.xlsx'; },
    SetDocumentName: function () {},
    onDocumentModifiedChanged: function () {},
    OnSave: function () {},
  };
  api.isDocumentLoadComplete = true;
  api.collaborativeEditing.handlers.add('sendChanges', function () { api._onSaveChanges.apply(api, arguments); });
  AscCommon.History.UserSaveMode = true;

  // The autosave as the timer of sdkjs runs it, without its waits. The first
  // tick after a save only notes the time, the second sends the changes.
  api.autoSaveGap = 1;
  api.autoSaveGapFast = 0;
  api.intervalWaitAutoSave = 0;
  function autosave() {
    api._autoSave();
    api._autoSave();
  }

  function modified() {
    return { haveChanges: AscCommon.History.Have_Changes(), isDocumentModified: api.asc_isDocumentModified() };
  }
  function edit(ref, value) { ws().getRange2(ref).setValue(value); }
  function undo() { api.asc_Undo(); }
  function redo() { api.asc_Redo(); }
  // Ctrl+S, and the file written or not.
  function save() {
    api.asc_Save();
    window.DesktopOfflineAppDocumentEndSave(0);
  }
  function failedSave() {
    api.asc_Save();
    window.DesktopOfflineAppDocumentEndSave(2);
  }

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
  run(HELPERS);
}

const CHANGED = { haveChanges: true, isDocumentModified: true };
const UNCHANGED = { haveChanges: false, isDocumentModified: false };

// Runs the steps of a case in a fresh editor: [what the user does, the code,
// whether the sheet has changes after it]. The autosave runs after each step.
function checkCase(name, steps, prepare = '') {
  openEditor();
  run(prepare);
  for (const [label, code, expected] of steps) {
    run(code);
    same(`${name}: ${label}`, run('modified()'), expected);
    run('autosave()');
    same(`${name}: ${label}, autosaved`, run('modified()'), expected);
  }
}

checkCase('save, undo, edit', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Ctrl+S again', `save()`, UNCHANGED],
]);
// The fix leaves the recovery session as it was: a batch is "the index the
// session is cut at/the changes added", and nothing is sent between them.
same('save, undo, edit: recovery batches', run('recovery'), ['null/2', '2/0', '0/0', '0/2', '2/0']);

// The edit comes before the autosave has seen the undo.
openEditor();
run(`edit('B1', 'a'); autosave(); save(); autosave(); undo(); edit('D5', 'b');`);
same('save, undo, edit before the autosave', run('modified()'), CHANGED);
run('autosave()');
same('save, undo, edit before the autosave, autosaved', run('modified()'), CHANGED);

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

// No save yet: the first point is the opened file.
checkCase('edit, undo before any save', [
  ['a in B1', `edit('B1', 'a')`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
  ['b in D5', `edit('D5', 'b')`, CHANGED],
  ['Ctrl+Z again', `undo()`, UNCHANGED],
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
