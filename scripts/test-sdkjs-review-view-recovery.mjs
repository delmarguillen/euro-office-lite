// Checks that the recovery session of a document follows what the user sees
// around the Final and Original views of the review, with the sdkjs patches
// applied. The views show the document in a point of their own, which is
// undone when the view is left; nothing of that point may reach the recovery
// session, and nothing the user did before entering may be missing from it
// while the view is shown or after it is left.
//
// The recovery session is kept as the backend keeps it (recovery.rs): a batch
// with a deleteIndex keeps that many changes and drops the rest, then appends
// its own. What the user sees is the changes of the points of History up to
// the current one, which is what a recovery after a crash replays.
//
// The editor error is the one sdkjs raises for an unhandled exception in the
// editor frame: the bridge then leaves a review view and sends the pending
// changes with its own retry (_eoKeepDocumentAfterEditingError of
// src/bridge.js, run here as it is), and the interface advises Save as, which
// must write the document under the view. With no error, Save as and Export
// are refused in a view, as every other save.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-review-view-recovery.mjs [path/to/sdkjs]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { makeReport, openWordEditor } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const { same, finish } = makeReport();

// The autosave as the timer of sdkjs runs it, without its waits.
const EDITOR = `
  api.DocInfo = new Asc.asc_CDocInfo();
  api.autoSaveGap = 1;
  api.autoSaveGapFast = -1;
  api.autoSaveGapSlow = -1;
  api.intervalWaitAutoSave = 0;
  function autosave() { api._autoSave(); }
  function autosaves(count) { for (var tick = 0; tick < count; ++tick) autosave(); }
  function undo() { api.Undo(); }
  function redo() { api.Redo(); }

  addParagraph('one two three');
  recalculate();

  function selectWord(index) {
    doc.MoveCursorToStartPos();
    for (var word = 0; word < index; ++word) doc.MoveCursorRight(false, true);
    doc.MoveCursorRight(true, true);
  }
  // Two edits of one point each.
  function editX() { selectWord(0); api.put_TextPrBold(true); }
  function editY() { selectWord(1); api.put_TextPrItalic(true); }
  function typeTracked(text) {
    doc.SetLocalTrackRevisions(true);
    doc.RemoveSelection();
    doc.MoveCursorToEndPos();
    doc.EnterText(text);
    doc.SetLocalTrackRevisions(false);
  }

  function enterView(isFinal) { api.asc_BeginViewModeInReview(isFinal); }
  function leaveView() { api.asc_EndViewModeInReview(); }

  // The recovery session as recovery.rs keeps it.
  var recoveryLog = [];
  var keepBatch = AscDesktopEditor.LocalFileSaveChanges;
  AscDesktopEditor.LocalFileSaveChanges = function (changes, deleteIndex, count) {
    keepBatch.apply(this, arguments);
    if (null !== deleteIndex && undefined !== deleteIndex)
      recoveryLog.length = Math.min(recoveryLog.length, Math.max(0, deleteIndex));
    if (count > 0) recoveryLog.push.apply(recoveryLog, String(changes).split('","'));
  };
  // The changes a recovery replays, against the ones of the points up to the current one.
  function changesSeen() {
    var history = AscCommon.History;
    var sum = 0;
    for (var index = 0; index <= history.Index; ++index) sum += history.Points[index].Items.length;
    return sum;
  }
  // In a view, every point but the last one, which is the view's own.
  function changesUnderView() {
    var history = AscCommon.History;
    var sum = 0;
    for (var index = 0; index < history.Index; ++index) sum += history.Points[index].Items.length;
    return sum;
  }
  function recoveryState() { return { recovered: recoveryLog.length, seen: changesSeen() }; }
  function inRecovery() { return recoveryLog.length; }
  function historyState() {
    var history = AscCommon.History;
    return {
      index: history.Index, savedIndex: history.SavedIndex, userSavedIndex: history.UserSavedIndex,
      haveChangesForRecovery: history.Have_Changes(true), batches: recovery.slice(),
    };
  }

  // A saved document with a word the review tracks, so the views differ.
  function savedTrackedDocument() {
    typeTracked(' four');
    autosave();
    save();
    autosave();
  }
`;

// What the bridge runs when sdkjs reports EditingError: its own retry, with
// the waits between tries run when the check drains them.
function bridgeRetry() {
  const bridgePath = fileURLToPath(new URL('../src/bridge.js', import.meta.url));
  const source = readFileSync(bridgePath, 'utf8').replace(/\r\n/g, '\n');
  const start = source.indexOf('var _EO_PENDING_CHANGES_TRIES = 10;');
  const end = source.indexOf('function _eoIsEditingError(id) {', start);
  if (start < 0 || end < 0) throw new Error('bridge.js: cannot find _eoKeepDocumentAfterEditingError');
  const code = source.slice(start, end);
  const wait = 'setTimeout(sendAgain, _EO_PENDING_CHANGES_RETRY_MS);';
  if (!code.includes(wait)) throw new Error('bridge.js: the retry of _eoSendPendingChanges changed');
  return `
  var bridgeLogs = [];
  var bridgeWaits = [];
  window._eoLog = function (line) { bridgeLogs.push(line); };
  AscDesktopEditor._editorWindow = window;
  ${code.replace(wait, 'bridgeWaits.push(sendAgain);')}
  // sdkjs sends EditingError and puts the editor in view mode; the bridge
  // marks the editor and, once the task of the error has ended, keeps the document.
  function editorError() {
    api.isViewMode = true;
    api.__eoEditingError = true;
    // A bridge without it sent the pending changes alone.
    if (typeof _eoKeepDocumentAfterEditingError === 'function') _eoKeepDocumentAfterEditingError(api);
    else _eoSendPendingChanges(api, _EO_PENDING_CHANGES_TRIES);
    while (bridgeWaits.length) bridgeWaits.shift()();
  }
  function inView() { return doc.IsViewModeInReview(); }

  // The notice of the bridge for a Save as that cannot leave the view.
  var notLeftNotices = 0;
  window._eoTellReviewViewNotLeft = function () { notLeftNotices += 1; };
  // Leaving the view fails from here on, the way fail does it.
  function breakLeaving(fail) { doc.SetDisplayModeInReview = fail; }
  // A Save as by hand, and whether it ended in an exception.
  function saveAsByHand() {
    try {
      ask(askSaveAs);
      return 'ended';
    } catch (error) {
      return 'threw ' + error.message;
    }
  }
  function recoveryLines() {
    return bridgeLogs.filter(function (line) { return line.indexOf('[RECOVER]') === 0; });
  }
  `;
}

let run;
function openDocument() {
  run = openWordEditor(sdkjsRoot, { desktop: true });
  installDesktopApp(run, 'word');
  run(EDITOR);
  run(bridgeRetry());
}

// Control: with no view, the recovery session follows every edit and undo.
openDocument();
run('savedTrackedDocument(); editX(); autosave(); editY(); autosave(); undo(); autosaves(3);');
{
  const state = run('recoveryState()');
  same('control: an undo with no view reaches the recovery session', state.recovered, state.seen);
}

// Case 1. An undo above the saved point, then a view entered before the
// autosave has seen the undo. The point of the view moves SavedIndex down to
// the current point; the autosave sends nothing in the view; leaving it undoes
// that point and leaves History with nothing to send. The recovery session
// keeps the edit the user undid.
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  const name = `undo, then the ${view} view before the autosave`;
  openDocument();
  run('savedTrackedDocument(); editX(); autosave(); editY(); autosave();');
  run(`undo(); enterView(${isFinal}); autosave(); leaveView(); autosaves(3);`);
  const state = run('recoveryState()');
  same(`${name}: after the view is left, the recovery session has what the user sees`, state.recovered, state.seen);
  console.log(`info ${name}: ${JSON.stringify(run('historyState()'))}`);
}

// Case 2. An edit made before the autosave has seen it, then a view. The
// recovery session must have it while the view is shown, and never the point
// of the view.
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  const name = `an edit, then the ${view} view before the autosave`;
  openDocument();
  run('savedTrackedDocument(); editX();');
  run(`enterView(${isFinal}); autosaves(3);`);
  same(`${name}: in the view, the recovery session has the edit and nothing of the view`, run('inRecovery()'), run('changesUnderView()'));
  console.log(`info ${name}, in the view: ${JSON.stringify(run('historyState()'))}`);
  run('leaveView(); autosaves(3);');
  const state = run('recoveryState()');
  same(`${name}: after the view is left, the recovery session has what the user sees`, state.recovered, state.seen);
}

// With no error, Save as and Export by hand are refused in a view: they would
// write the view and mark as saved a point undone when it is left.
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  const name = `an edit, the ${view} view, Save as and Export by hand`;
  openDocument();
  run('savedTrackedDocument(); editX();');
  run(`enterView(${isFinal}); refusedSaveAs(); refusedExport();`);
  same(`${name}: the app is asked for no file`, run('takeSaveFaults()'), []);
  same(`${name}: the view is still shown`, run('inView()'), true);
  same(`${name}: the recovery session has the edit and nothing of the view`, run('inRecovery()'), run('changesUnderView()'));
}

// Case 2 with the editor error inside the view: the bridge leaves the view and
// sends what is pending, and the Save as the interface advises writes the
// document under the view.
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  const name = `an edit, the ${view} view, an editor error`;
  openDocument();
  run('savedTrackedDocument(); editX();');
  run(`enterView(${isFinal}); editorError();`);
  same(`${name}: the view is left`, run('inView()'), false);
  const state = run('recoveryState()');
  same(`${name}: the recovery session has the edit and nothing of the view`, state.recovered, state.seen);
  same(`${name}: the bridge gives up on no changes`, run('bridgeLogs.filter(function (line) { return line.indexOf("not sent") !== -1; })'), []);
  const asked = run('savesAsked()');
  run('ask(askSaveAs); takeSaveFaults();');
  same(`${name}: Save as asks the app for a file`, run('savesAsked()') - asked, 1);
}

// The editor error marks the editor before the bridge has left the view: a
// Save as then leaves it itself, and writes the document under it.
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  const name = `an edit, the ${view} view, Save as right after an editor error`;
  openDocument();
  run('savedTrackedDocument(); editX();');
  run(`enterView(${isFinal}); api.isViewMode = true; api.__eoEditingError = true;`);
  const asked = run('savesAsked()');
  run('ask(askSaveAs); takeSaveFaults();');
  same(`${name}: Save as asks the app for a file`, run('savesAsked()') - asked, 1);
  same(`${name}: the view is left`, run('inView()'), false);
}

// A view entered while the editor cannot save keeps the edit pending: the
// bridge counts nothing to send in the view, and after an editor error it
// leaves the view and sends the edit.
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  const name = `an edit, the ${view} view entered while the editor cannot save`;
  openDocument();
  run('savedTrackedDocument(); editX();');
  run(`whileCannotSave(function () { enterView(${isFinal}); }); autosaves(3);`);
  same(`${name}: in the view, History has changes the recovery session has not got`, run('AscCommon.History.Have_Changes(true)'), true);
  same(`${name}: in the view, the bridge has nothing to send`, run('_eoHasPendingChanges(api)'), false);
  run('editorError();');
  same(`${name}: after an editor error, the view is left`, run('inView()'), false);
  const state = run('recoveryState()');
  same(`${name}: after an editor error, the recovery session has what the user sees`, state.recovered, state.seen);
  same(`${name}: after an editor error, the bridge gives up on no changes`, run('bridgeLogs.filter(function (line) { return line.indexOf("not sent") !== -1; })'), []);
}

// Leaving the view fails after an editor error: it throws, or it returns with
// the document still in the view. The view is no document: nothing of it may
// reach the recovery session, which keeps what it had before the error (what
// Recover opens), and Save as may neither write it nor pass for a save.
const FAILED_LEAVES = [
  ['throws', 'function () { throw new Error("leaving failed"); }'],
  ['leaves the document in the view', 'function () {}'],
  // The point of the view undone, then a throw before the points set aside are back.
  ['throws halfway', 'function () { this.CollaborativeEditing.Set_GlobalLock(false); this.Document_Undo(); throw new Error("leaving failed"); }'],
];
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  for (const [how, fail] of FAILED_LEAVES) {
    const name = `an edit, the ${view} view, an editor error, leaving it ${how}`;
    openDocument();
    run('savedTrackedDocument(); editX();');
    run(`enterView(${isFinal}); breakLeaving(${fail});`);
    const batches = run('recovery.slice()');
    const underView = run('changesUnderView()');
    run('editorError();');
    same(`${name}: the document is still in the view`, run('inView()'), true);
    same(`${name}: the recovery session gets no batch after the error`, run('recovery.slice()'), batches);
    same(`${name}: the recovery session has the edit and nothing of the view`, run('inRecovery()'), underView);
    same(`${name}: the log says the view was not left and nothing was sent`,
      run('recoveryLines().filter(function (line) { return line.indexOf("review view") !== -1 && line.indexOf("not sent") !== -1; }).length'), 1);
    const asked = run('savesAsked()');
    const savedPoint = run('AscCommon.History.UserSavedIndex');
    same(`${name}: Save as ends without an exception`, run('saveAsByHand()'), 'ended');
    same(`${name}: Save as asks the app for no file`, run('savesAsked()') - asked, 0);
    same(`${name}: Save as marks no point as saved`, run('AscCommon.History.UserSavedIndex'), savedPoint);
    same(`${name}: Save as says the document was not saved`, run('notLeftNotices'), 1);
    run('takeSaveFaults();');
  }
}

// A view entered while the editor could not save kept the edit pending. If
// the view cannot be left the edit is lost to the recovery session, which
// still sends nothing of the view.
{
  const name = 'an edit, the original view entered while the editor cannot save, an editor error, leaving it throws';
  openDocument();
  run('savedTrackedDocument(); editX();');
  run('whileCannotSave(function () { enterView(false); }); autosaves(3); breakLeaving(function () { throw new Error("leaving failed"); });');
  const batches = run('recovery.slice()');
  run('editorError();');
  same(`${name}: the recovery session gets no batch after the error`, run('recovery.slice()'), batches);
  same(`${name}: the log says the view was not left and nothing was sent`,
    run('recoveryLines().filter(function (line) { return line.indexOf("review view") !== -1 && line.indexOf("not sent") !== -1; }).length'), 1);
}

// The same, with Save as asked for before the bridge has tried to leave the
// view: Save as tries itself, and a failure leaves it as above.
for (const [view, isFinal] of [['original', false], ['final', true]]) {
  for (const [how, fail] of FAILED_LEAVES) {
    const name = `an edit, the ${view} view, Save as right after an editor error, leaving it ${how}`;
    openDocument();
    run('savedTrackedDocument(); editX();');
    run(`enterView(${isFinal}); breakLeaving(${fail}); api.isViewMode = true; api.__eoEditingError = true;`);
    const asked = run('savesAsked()');
    const savedPoint = run('AscCommon.History.UserSavedIndex');
    same(`${name}: Save as ends without an exception`, run('saveAsByHand()'), 'ended');
    same(`${name}: Save as asks the app for no file`, run('savesAsked()') - asked, 0);
    same(`${name}: Save as marks no point as saved`, run('AscCommon.History.UserSavedIndex'), savedPoint);
    same(`${name}: Save as says the document was not saved`, run('notLeftNotices'), 1);
    same(`${name}: the document is still in the view`, run('inView()'), true);
    run('takeSaveFaults();');
  }
}

finish();
