// Checks that a document and a presentation send nothing to the recovery
// session while a group of actions is under way or the editor of a chart is
// open, and send the edit made then once either is over, with the sdkjs
// patches applied. A batch sent in the middle would record an action half
// made. The autosave and the call the bridge retries after an editor error
// (asc_Save(true)) both run while the condition holds.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-recovery-while-cannot-save.mjs [path/to/sdkjs]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { makeReport, openSlideEditor, openWordEditor } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const { same, finish } = makeReport();

const AUTOSAVE = `
  api.DocInfo = new Asc.asc_CDocInfo();
  api.autoSaveGap = 1;
  api.autoSaveGapFast = -1;
  api.autoSaveGapSlow = -1;
  api.intervalWaitAutoSave = 0;
  function autosave() { api._autoSave(); }
  // What the bridge calls, and retries, to send the pending changes.
  function recoverySave() { api.asc_Save(true); }

  var conditions = {
    group: { begin: function () { api.startGroupActions(); }, end: function () { api.endGroupActions(); } },
    chart: { begin: function () { api.isOpenedFrameEditor = true; }, end: function () { api.isOpenedFrameEditor = false; } },
  };
  function changesBatches() {
    return recovery.filter(function (batch) { return batch.split('/')[1] !== '0'; }).length;
  }
`;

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
  ];
  function format(index) { formats[index](); }
`;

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
  ];
  function format(index) {
    selectTitle();
    formats[index]();
  }
`;

let run;
const EDITORS = [
  ['document', () => { run = openWordEditor(sdkjsRoot, { desktop: true }); installDesktopApp(run, 'word'); run(AUTOSAVE + DOCUMENT); }],
  ['presentation', () => { run = openSlideEditor(sdkjsRoot, { desktop: true }); installDesktopApp(run, 'slide'); run(AUTOSAVE + PRESENTATION); }],
];

for (const [editor, open] of EDITORS) {
  for (const condition of ['group', 'chart']) {
    const name = `${editor}: an edit ${condition === 'group' ? 'in a group of actions' : 'with the chart editor open'}`;
    open();
    run('format(0); autosave(); save(); autosave();');
    const before = run('recovery.length');
    run(`format(1); conditions.${condition}.begin(); autosave(); recoverySave(); autosave();`);
    same(`${name}: nothing reaches the recovery session meanwhile`, run('recovery.slice(' + before + ')'), []);
    run(`conditions.${condition}.end(); autosave(); autosave();`);
    same(`${name}: the edit reaches it once after`, run('changesBatches()'), 2);
    same(`${name}: what the app was asked to write`, run('takeSaveFaults()'), []);
  }
}

finish();
