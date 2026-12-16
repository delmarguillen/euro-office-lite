// Checks that a document and a presentation say they have changes after a
// save, an undo and a new edit, with the sdkjs patches applied. Both editors
// keep their changes in the History of word/Editor/History.js. The new edit
// drops the point the user saved, so nothing leads back to the saved file: the
// document has changes until the next save, whatever is undone or redone after
// it. An undo and a redo back to the saved point leave it without changes.
//
// The editors are the desktop ones, with the app around them as in
// scripts/test-sdkjs-sheet-undo-after-save.mjs: Ctrl+S is asc_Save and the
// answer the bridge gives when the file is written, Save as and Export are the
// asc_DownloadAs of src/editor-patches.js, and the autosave of sdkjs hands
// every change to the recovery session. Each step is checked before and after
// the autosave runs, by the question the editor answers the app with and by
// the answer the app has kept, which is what a close asks by.
//
// A save the editor refuses asks the app for nothing and leaves nothing
// behind: by canSave, during a long action, a group of actions or another
// save, with the editor of a chart open and, in a document, inside the Final
// and Original views of the review.
//
// A format is set on a word or on the title of a slide through the api, as its
// toolbar button does, and a letter is typed through the model. Each makes
// one point in History.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-document-undo-after-save.mjs [path/to/sdkjs]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { BEING_WRITTEN, CHANGED, REFUSED_GESTURES, UNCHANGED, installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { makeReport, openSlideEditor, openWordEditor } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const { same, finish } = makeReport();

// The autosave as the timer of sdkjs runs it, without its waits: a tick sends
// the changes it finds.
const AUTOSAVE = `
  api.DocInfo = new Asc.asc_CDocInfo();
  api.autoSaveGap = 1;
  api.autoSaveGapFast = -1;
  api.autoSaveGapSlow = -1;
  api.intervalWaitAutoSave = 0;
  function autosave() { api._autoSave(); }

  function undo() { api.Undo(); }
  function redo() { api.Redo(); }

  // Both editors save nothing during a long action.
  function whileBusy(gesture) {
    api.sync_StartAction(Asc.c_oAscAsyncActionType.BlockInteraction, Asc.c_oAscAsyncAction.SlowOperation);
    gesture();
    api.sync_EndAction(Asc.c_oAscAsyncActionType.BlockInteraction, Asc.c_oAscAsyncAction.SlowOperation);
  }
  // Nor during a group of actions, which is a point of History, nor while
  // the editor of a chart is open over them.
  function inGroupOfActions(gesture) {
    api.startGroupActions();
    gesture();
    api.endGroupActions();
  }
  function withChartEditorOpen(gesture) {
    api.isOpenedFrameEditor = true;
    gesture();
    api.isOpenedFrameEditor = false;
  }
`;

// One paragraph of three words. format(0) to format(3) are four edits.
const DOCUMENT = `
  addParagraph('one two three');
  recalculate();

  function selectWord(index) {
    doc.MoveCursorToStartPos();
    for (var word = 0; word < index; ++word) doc.MoveCursorRight(false, true);
    doc.MoveCursorRight(true, true);
  }
  var formats = [
    function () { selectWord(0); api.put_TextPrBold(true); },
    function () { selectWord(1); api.put_TextPrItalic(true); },
    function () { selectWord(2); api.put_TextPrBold(true); },
    function () { selectWord(2); api.put_TextPrItalic(true); },
  ];
  function format(index) { formats[index](); }
  function type(text) {
    doc.RemoveSelection();
    doc.MoveCursorToEndPos();
    doc.EnterText(text);
  }
  function text() { return documentText().join('|'); }
`;

// One slide with a title. The slide is the file as it was opened: no point of
// History leads to it.
const PRESENTATION = `
  presentation.addNextSlide(0);
  var title = (function () {
    var track = new AscFormat.NewShapeTrack('rect', 0, 0, AscFormat.GetDefaultTheme(), null, null, null, 0);
    track.track({}, 100, 100);
    var shape = track.getShape(false, AscTest.DrawingDocument, null);
    shape.setBDeleted(false);
    shape.setParent(presentation.GetCurrentSlide());
    shape.addToDrawingObjects();
    shape.setNvSpPr(new AscFormat.UniNvPr());
    var placeholder = new AscFormat.Ph();
    placeholder.setType(AscFormat.phType_title);
    shape.nvSpPr.nvPr.setPh(placeholder);
    shape.setTxBody(AscFormat.CreateTextBodyFromString('Title of the slide', AscTest.DrawingDocument, shape));
    shape.recalculate();
    return shape;
  })();
  AscCommon.History.Clear();
  api.CheckChangedDocument();

  function selectTitle() {
    var controller = presentation.GetCurrentController();
    controller.resetSelection();
    title.select(controller, 0);
  }
  var formats = [
    function () { api.put_TextPrBold(true); },
    function () { api.put_TextPrItalic(true); },
    function () { api.put_TextPrUnderline(true); },
    function () { api.put_TextPrStrikeout(true); },
  ];
  function format(index) {
    selectTitle();
    formats[index]();
  }
`;

let run;
function openDocument() {
  run = openWordEditor(sdkjsRoot, { desktop: true });
  installDesktopApp(run, 'word');
  run(AUTOSAVE + DOCUMENT);
}
function openPresentation() {
  run = openSlideEditor(sdkjsRoot, { desktop: true });
  installDesktopApp(run, 'slide');
  run(AUTOSAVE + PRESENTATION);
}

// Runs the steps of a case in a fresh editor: [what the user does, the code,
// what the document says of its changes after it]. The autosave runs after
// each step, unless the step ends in null: the next one then comes before the
// autosave has seen it.
function checkCase(open, name, steps) {
  open();
  checkSteps(name, steps);
  checkSaves(name);
}

function checkSteps(name, steps) {
  for (const [label, code, expected, autosaved = expected] of steps) {
    run(code);
    same(`${name}: ${label}`, run('modified()'), expected);
    if (autosaved === null) continue;
    run('autosave()');
    same(`${name}: ${label}, autosaved`, run('modified()'), autosaved);
  }
}

// Each save of the steps asked the app for one request of its kind, the
// autosave for none, and no save is left running.
function checkSaves(name) {
  same(`${name}: what the app was asked to write`, run('takeSaveFaults()'), []);
}

// The cases both editors share, on edits of one point each.
function checkEditor(open, editor) {
  checkCase(open, `${editor}: save, undo, edit`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+S again', `save()`, UNCHANGED],
  ]);
  same(`${editor}: save, undo, edit: both Ctrl+S write the file`, run('savesAsked()'), 2);
  // The second edit reaches the recovery session as any edit does. Without
  // the fix the editor saw nothing to save in it, and the autosave left it out.
  same(`${editor}: save, undo, edit: recovery batches`, run('recovery').map(batchKind), ['first', 'empty', 'cut to 0', 'changes', 'empty']);

  checkCase(open, `${editor}: save, undo, edit before the autosave`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED, null],
    ['second format', `format(1)`, CHANGED],
  ]);

  // A save that fails puts back the saved point History had when it began.
  // The edit made before the autosave had moved that point to the one under
  // it, which the last undo comes back to.
  checkCase(open, `${editor}: save, undo, edit before the autosave, a save that fails`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED, null],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+S that fails', `failedSave()`, CHANGED],
    ['Ctrl+Z after it', `undo()`, CHANGED],
    ['Ctrl+Y', `redo()`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
  ]);

  checkCase(open, `${editor}: undo two, edit`, [
    ['first format', `format(0)`, CHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['Ctrl+Z again', `undo()`, CHANGED],
    ['third format', `format(2)`, CHANGED],
    ['fourth format', `format(3)`, CHANGED],
  ]);

  checkCase(open, `${editor}: undo one, edit two`, [
    ['first format', `format(0)`, CHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['third format', `format(2)`, CHANGED],
    ['fourth format', `format(3)`, CHANGED],
  ]);

  // Nothing was dropped: redo leads back to the saved point.
  checkCase(open, `${editor}: undo, redo`, [
    ['first format', `format(0)`, CHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['Ctrl+Z again', `undo()`, CHANGED],
    ['Ctrl+Y', `redo()`, CHANGED],
    ['Ctrl+Y again', `redo()`, UNCHANGED],
  ]);

  checkCase(open, `${editor}: save, edit, undo`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+Z', `undo()`, UNCHANGED],
    ['Ctrl+Y', `redo()`, CHANGED],
  ]);

  // No save yet: the first point is the opened file.
  checkCase(open, `${editor}: edit, undo before any save`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+Z', `undo()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+Z again', `undo()`, UNCHANGED],
  ]);

  // Once the saved point is dropped no point is the saved file, and a save
  // that fails does not make one of the current point.
  checkCase(open, `${editor}: after the saved point is dropped`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['Ctrl+S that fails', `failedSave()`, CHANGED],
    ['Ctrl+Y', `redo()`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z after the save', `undo()`, CHANGED],
    ['Ctrl+Y after the save', `redo()`, UNCHANGED],
  ]);

  // Save as writes the document as it is into the file the window goes on
  // with: that point is the saved one from then on.
  checkCase(open, `${editor}: save as`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Save as', `saveAs()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['Ctrl+Y', `redo()`, UNCHANGED],
  ]);
  // Save as moves the point of the user's save only: the recovery session
  // gets the change it had not been sent yet.
  checkCase(open, `${editor}: save as before the autosave`, [
    ['first format', `format(0)`, CHANGED, null],
    ['Save as', `saveAs()`, UNCHANGED],
  ]);
  same(`${editor}: save as before the autosave: recovery batches`, run('recovery').map(batchKind), ['first']);
  // The edit made before the autosave left History asking for a save,
  // whatever the point: the Save as is that save.
  checkCase(open, `${editor}: save as after an edit before the autosave`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED, null],
    ['second format', `format(1)`, CHANGED],
    ['Save as', `saveAs()`, UNCHANGED],
    ['Ctrl+Z after it', `undo()`, CHANGED],
  ]);

  // A Save as that is cancelled and an Export leave the window on its file.
  checkCase(open, `${editor}: save as that is cancelled`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Save as, cancelled', `cancelledSaveAs()`, CHANGED],
    ['Ctrl+Z', `undo()`, UNCHANGED],
  ]);
  checkCase(open, `${editor}: export`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Export with no changes', `exportCopy()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Export', `exportCopy()`, CHANGED],
    ['Ctrl+Z', `undo()`, UNCHANGED],
  ]);
  checkCase(open, `${editor}: save as after the saved point is dropped`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Save as, cancelled', `cancelledSaveAs()`, CHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['Save as', `saveAs()`, UNCHANGED],
    ['Ctrl+Y', `redo()`, CHANGED],
  ]);

  // A Ctrl+S the editor refuses is over: the autosave after it sends the
  // change to the recovery session and asks the app for no save. Left as the
  // user's save, it made the autosave write the file.
  checkCase(open, `${editor}: Ctrl+S refused while the editor is busy`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED, null],
    ['Ctrl+S while busy', `whileBusy(refusedSave)`, CHANGED],
    ['Ctrl+Z', `undo()`, UNCHANGED],
  ]);
  same(`${editor}: Ctrl+S refused while the editor is busy: one Ctrl+S writes the file`, run('savesAsked()'), 1);
  // The undo back to the saved point sends nothing: the autosave of these
  // editors skips a document that says it has no changes.
  same(`${editor}: Ctrl+S refused while the editor is busy: recovery batches`, run('recovery').map(batchKind), ['first', 'empty', 'changes']);

  // The Save as after it asks the app for the Save as alone, with the change
  // the recovery session had not been sent: cancelled, the file is as the
  // Ctrl+S before left it.
  checkCase(open, `${editor}: save as that is cancelled after a Ctrl+S refused`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED, null],
    ['Ctrl+S while busy', `whileBusy(refusedSave)`, CHANGED, null],
    ['Save as, cancelled', `cancelledSaveAs()`, CHANGED],
    ['Ctrl+Z', `undo()`, UNCHANGED],
  ]);
  same(`${editor}: save as that is cancelled after a Ctrl+S refused: the app was asked twice`, run('savesAsked()'), 2);
  same(`${editor}: save as that is cancelled after a Ctrl+S refused: recovery batches`, run('recovery').map(batchKind), ['first', 'empty', 'changes']);

  // canSave alone refuses a gesture too, with no long action under way. The
  // autosave after it has the second format to send: it asks the app for no
  // save.
  for (const [gesture, refused] of REFUSED_GESTURES) {
    const name = `${editor}: ${gesture} refused while the editor cannot save`;
    checkCase(open, name, [
      ['first format', `format(0)`, CHANGED],
      ['Ctrl+S', `save()`, UNCHANGED],
      ['second format', `format(1)`, CHANGED, null],
      [`${gesture} refused`, `whileCannotSave(${refused})`, CHANGED],
      ['Ctrl+Z', `undo()`, UNCHANGED],
    ]);
    same(`${name}: one Ctrl+S writes the file`, run('savesAsked()'), 1);
    same(`${name}: recovery batches`, run('recovery').map(batchKind), ['first', 'empty', 'changes']);
  }

  // While the bridge writes the file the editor counts the point as saved and
  // refuses every other save: the one under way keeps the saved point it has
  // to put back. It fails, and the saved point is the one of the Ctrl+S
  // before.
  checkCase(open, `${editor}: gestures while the file is being written, a save that fails`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
    ['second format', `format(1)`, CHANGED],
    ['Ctrl+S, the file not written yet', `beginSave()`, BEING_WRITTEN],
    ['Ctrl+S again', `refusedSave()`, BEING_WRITTEN],
    ['Save as', `refusedSaveAs()`, BEING_WRITTEN],
    ['Export', `refusedExport()`, BEING_WRITTEN],
    ['the save fails', `failBegunSave()`, CHANGED],
    ['Ctrl+Z', `undo()`, UNCHANGED],
    ['Ctrl+Y', `redo()`, CHANGED],
    ['Ctrl+S', `save()`, UNCHANGED],
  ]);
  same(`${editor}: gestures while the file is being written, a save that fails: the app was asked three times`, run('savesAsked()'), 3);

  // The file is written: the refused Ctrl+S is over, and the autosave that
  // sends the undo after it asks the app for no save.
  checkCase(open, `${editor}: Ctrl+S while the file is being written`, [
    ['first format', `format(0)`, CHANGED],
    ['Ctrl+S, the file not written yet', `beginSave()`, BEING_WRITTEN],
    ['Ctrl+S again', `refusedSave()`, BEING_WRITTEN],
    ['the file is written', `writeBegunSave()`, UNCHANGED],
    ['Ctrl+Z', `undo()`, CHANGED],
    ['Ctrl+Y', `redo()`, UNCHANGED],
  ]);
  same(`${editor}: Ctrl+S while the file is being written: one Ctrl+S writes the file`, run('savesAsked()'), 1);

  // A save in a group of actions would write the actions made so far and
  // make that point the saved one; one with the editor of a chart open, a
  // chart half edited.
  for (const [where, during] of NO_SAVE_DURING) {
    const name = `${editor}: save ${where}`;
    checkCase(open, name, [
      ['first format', `format(0)`, CHANGED],
      ['Ctrl+S', `save()`, UNCHANGED],
      ['second format', `format(1)`, CHANGED],
      ...REFUSED_GESTURES.map(([gesture, refused]) => [`${gesture} ${where}`, `${during}(${refused})`, CHANGED]),
      ['Save as after it', `saveAs()`, UNCHANGED],
    ]);
    same(`${name}: the app was asked twice`, run('savesAsked()'), 2);
  }
}

const NO_SAVE_DURING = [
  ['in a group of actions', 'inGroupOfActions'],
  ['with the chart editor open', 'withChartEditorOpen'],
];

// A batch of the recovery session is "the index the session is cut at/the
// changes added". How many changes a format makes is not what is checked.
function batchKind(batch) {
  const [cutAt, added] = batch.split('/');
  if (cutAt === 'null') return 'first';
  if (added !== '0') return 'changes';
  return cutAt === '0' ? 'cut to 0' : 'empty';
}

checkEditor(openDocument, 'document');
checkEditor(openPresentation, 'presentation');

checkCase(openDocument, 'document: save, undo, type', [
  ['x typed', `type('x')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['y typed', `type('y')`, CHANGED],
  ['Ctrl+S again', `save()`, UNCHANGED],
]);
same('document: save, undo, type: both Ctrl+S write the file', run('savesAsked()'), 2);
same('document: save, undo, type: the text', run('text()'), 'one two threey');

// History joins the letters of a word into one point, the ones typed after a
// save into a point of their own. With the saved point dropped the letters
// typed next are joined too.
checkCase(openDocument, 'document: letters joined into one point', [
  ['a typed', `type('a')`, CHANGED],
  ['b typed', `type('b')`, CHANGED],
  ['c typed', `type('c')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['d typed', `type('d')`, CHANGED],
  ['e typed', `type('e')`, CHANGED],
  ['f typed', `type('f')`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
  ['Ctrl+Z again', `undo()`, CHANGED],
  ['g typed', `type('g')`, CHANGED],
  ['h typed', `type('h')`, CHANGED],
  ['i typed', `type('i')`, CHANGED],
  ['Ctrl+Z after them', `undo()`, CHANGED],
]);
same('document: letters joined into one point: the text', run('text()'), 'one two three');

// The final view of the review sets the points after the current one aside,
// shows the document in a point of its own and puts them back when it is
// left. The point of the user's save comes back with them: Ctrl+Y leads to
// the saved file, and a letter typed after it is not joined to the saved one.
const REVIEW_VIEWS = `
  function enterFinalView() { api.asc_BeginViewModeInReview(true); }
  function leaveFinalView() { api.asc_EndViewModeInReview(); }
  function enterOriginalView() { api.asc_BeginViewModeInReview(false); }
  function leaveOriginalView() { api.asc_EndViewModeInReview(); }

  // A word the review tracks as added: the final view shows it, the original
  // one does not.
  function typeTracked(text) {
    doc.SetLocalTrackRevisions(true);
    type(text);
    doc.SetLocalTrackRevisions(false);
  }
  // The file a save writes is the document as the editor has it then.
  serializeDocument = text;
  function whatTheUserHas() {
    return { text: text(), modified: modified(), writes: savesAsked(), recovery: recovery.slice() };
  }
`;
function openDocumentWithViews() {
  openDocument();
  run(REVIEW_VIEWS);
}
checkCase(openDocumentWithViews, 'document: the final view under the saved point', [
  ['x typed', `type('x')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED],
  ['final view', `enterFinalView()`, CHANGED],
  ['final view left', `leaveFinalView()`, CHANGED],
  ['Ctrl+Y', `redo()`, UNCHANGED],
  ['y typed', `type('y')`, CHANGED],
  ['Ctrl+Z after it', `undo()`, UNCHANGED],
]);
same('document: the final view under the saved point: the text', run('text()'), 'one two threex');

// Entered before the autosave has seen the undo, the view first sends it to
// the recovery session, as that autosave would have: its own point no longer
// moves the saved point of History down, and Ctrl+Y leads back to the saved
// file as in the case before. Ctrl+S there has nothing to write.
checkCase(openDocumentWithViews, 'document: the final view under the saved point, before the autosave', [
  ['x typed', `type('x')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['Ctrl+Z', `undo()`, CHANGED, null],
  ['final view, left', `enterFinalView(); leaveFinalView();`, CHANGED],
  ['Ctrl+Y', `redo()`, UNCHANGED],
  ['y typed', `type('y')`, CHANGED],
  ['Ctrl+Z after it', `undo()`, UNCHANGED],
  ['Ctrl+S after it', `refusedSave()`, UNCHANGED],
]);
same('document: the final view under the saved point, before the autosave: the text', run('text()'), 'one two threex');

// On the saved point the view sets no saved point aside.
checkCase(openDocumentWithViews, 'document: the final view on the saved point', [
  ['x typed', `type('x')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['final view, left', `enterFinalView(); leaveFinalView();`, UNCHANGED],
  ['y typed', `type('y')`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
]);
same('document: the final view on the saved point: the text', run('text()'), 'one two threex');

// Inside a view the editor does not tell the app of its changes: a close asks
// by what the app has kept from before. The point of the view is above every
// other, so the editor would answer that it has changes.
const VIEW_OF_UNCHANGED = { asked: true, closeAsks: false };

// A save inside a view would write the view, with every tracked change
// accepted or rejected, and make its point the saved one. That point is undone
// when the view is left, and the index it had is then the one of the next
// point made or redone: the document had changes and said it had none. The
// editor refuses the three ways to save there, and the autosave sends the
// recovery session nothing until the view is left.
const savedInView = 'document: save as in the final view under an undone edit';
checkCase(openDocumentWithViews, savedInView, [
  ['x typed', `type('x')`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
  ['final view', `enterFinalView()`, VIEW_OF_UNCHANGED],
  ['Save as in the final view', `refusedSaveAs()`, VIEW_OF_UNCHANGED],
  ['final view left', `leaveFinalView()`, UNCHANGED],
  ['original view, left', `enterOriginalView(); leaveOriginalView();`, UNCHANGED],
  ['Ctrl+Y', `redo()`, CHANGED],
]);
same(`${savedInView}: the text`, run('text()'), 'one two threex');
same(`${savedInView}: nothing was written`, run('savesAsked()'), 0);
checkSteps(savedInView, [['Ctrl+S', `save()`, UNCHANGED]]);
same(`${savedInView}: the file`, run('lastWritten()'), 'one two threex');
same(`${savedInView}: recovery batches`, run('recovery').map(batchKind), ['first', 'cut to 0', 'changes', 'empty']);
checkSaves(`${savedInView}, then Ctrl+S`);

// A word the review tracks is in the final view and not in the original one.
// The x typed after the Ctrl+S reaches the recovery session as the final view
// begins, before its point is made, and nothing of the views follows it.
const refusedInViews = 'document: save in the final and original views';
checkCase(openDocumentWithViews, refusedInViews, [
  ['a word typed, tracked', `typeTracked(' four')`, CHANGED],
  ['Ctrl+S', `save()`, UNCHANGED],
  ['x typed', `type('x')`, CHANGED, null],
  ['final view', `enterFinalView()`, CHANGED],
  ...REFUSED_GESTURES.map(([gesture, refused]) => [`${gesture} in the final view`, `${refused}()`, CHANGED]),
  ['final view left, original view', `leaveFinalView(); enterOriginalView();`, CHANGED],
]);
same(`${refusedInViews}: the text of the original view`, run('text()'), 'one two threex');
same(`${refusedInViews}: recovery batches inside the views`, run('recovery').map(batchKind), ['first', 'empty', 'changes']);
checkSteps(refusedInViews, [
  ...REFUSED_GESTURES.map(([gesture, refused]) => [`${gesture} in the original view`, `${refused}()`, CHANGED]),
  ['original view left', `leaveOriginalView()`, CHANGED],
  ['Ctrl+Z', `undo()`, UNCHANGED],
  ['Ctrl+Y', `redo()`, CHANGED],
]);
same(`${refusedInViews}: one Ctrl+S wrote the file`, run('savesAsked()'), 1);
same(`${refusedInViews}: the file`, run('lastWritten()'), 'one two three four');
same(`${refusedInViews}: the text`, run('text()'), 'one two three fourx');
same(`${refusedInViews}: recovery batches`, run('recovery').map(batchKind), ['first', 'empty', 'changes']);
checkSaves(`${refusedInViews}, the views left`);

// The views entered and left with no save asked for: the document, what it
// says of its changes, the file and the recovery session are as before them.
function checkViewsChangeNothing(name, prepare) {
  openDocumentWithViews();
  run(`${prepare} autosave();`);
  const before = run('whatTheUserHas()');
  run('enterFinalView(); autosave(); leaveFinalView(); autosave();');
  same(`document: the final view entered and left ${name}`, run('whatTheUserHas()'), before);
  run('enterOriginalView(); autosave(); leaveOriginalView(); autosave();');
  same(`document: the original view entered and left ${name}`, run('whatTheUserHas()'), before);
  checkSaves(`document: the views entered and left ${name}`);
}
const TRACKED_AND_SAVED = `typeTracked(' four'); autosave(); save();`;
checkViewsChangeNothing('on a document as it was opened', ``);
checkViewsChangeNothing('on the saved point', TRACKED_AND_SAVED);
checkViewsChangeNothing('above the saved point', `${TRACKED_AND_SAVED} type('x');`);
checkViewsChangeNothing('under the saved point', `${TRACKED_AND_SAVED} autosave(); undo();`);
checkViewsChangeNothing('with the saved point dropped', `${TRACKED_AND_SAVED} autosave(); undo(); autosave(); type('x');`);

// The autosave at rest sends nothing. An edit that moves the point of the
// user's save down, one made before the autosave has seen the undo under that
// save, leaves History asking for a save (ForceSave): the autosave then sends
// an empty batch at every tick until the next Ctrl+S. With the saved point
// already dropped there is none to move, and such an edit sends its changes
// once.
function checkRecovery(name, code, batches) {
  const seen = run('recovery.length');
  run(code);
  same(`autosave at rest: ${name}`, run('recovery').slice(seen).map(batchKind), batches);
  checkSaves(`autosave at rest: ${name}`);
}
const REST = `autosave(); autosave(); autosave();`;
function checkAutosaveAtRest(open, editor) {
  open();
  checkRecovery(`${editor}: after a save`, `format(0); autosave(); save(); ${REST}`, ['first', 'empty']);
  checkRecovery(`${editor}: after an edit the autosave saw the undo of`, `undo(); autosave(); format(1); ${REST}`, ['cut to 0', 'changes']);
  checkRecovery(`${editor}: after an edit before the autosave, the saved point dropped`, `undo(); format(2); ${REST}`, ['changes']);
  checkRecovery(`${editor}: after an edit before the autosave that drops the saved point`,
    `save(); autosave(); undo(); format(3); ${REST}`, ['empty', 'changes', 'empty', 'empty']);
  same(`autosave at rest: ${editor}: the document has changes`, run('modified()'), CHANGED);
  checkRecovery(`${editor}: after the next save`, `save(); ${REST}`, ['empty']);
  same(`autosave at rest: ${editor}: the document is saved`, run('modified()'), UNCHANGED);
}
checkAutosaveAtRest(openDocument, 'document');
checkAutosaveAtRest(openPresentation, 'presentation');

finish();
