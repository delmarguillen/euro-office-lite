// Run with the sdkjs patches applied. Exercise the presentation model and
// history with the slide editor's test doubles for the window and drawing.
import { makeReport, openSlideEditor } from './sdkjs-word-test-harness.mjs';

const run = openSlideEditor(process.argv[2] || undefined);
const { same, finish } = makeReport();

run(`
  editor.WordControl.m_oLogicDocument = presentation;
  editor.getLogicDocument = editor.private_GetLogicDocument;
  presentation.DrawingDocument.UpdateThumbnailsAttack = function () {};
  const visible = new Map();
  const events = [];
  editor.sync_AddComment = function (id, data) {
    visible.set(id, data.m_sText);
    events.push(['add', id]);
  };
  editor.sync_RemoveComment = function (id) {
    visible.delete(id);
    events.push(['remove', id]);
  };
  for (let i = 0; i < 5; ++i) {
    editor.WordControl.GoToPage(i - 1);
    presentation.addNextSlide(0);
  }
  const slides = presentation.Slides.slice();
  const target = slides[1];
  const data = new AscCommon.CCommentData();
  data.m_sText = 'Review B';
  const comment = new AscCommon.CComment(target.slideComments, data);
  comment.setPosition(10, 10);
  target.slideComments.addComment(comment);
  visible.set(comment.Get_Id(), data.m_sText);

  function rectangle(slide, group) {
    const track = new AscFormat.NewShapeTrack('rect', 0, 0, AscFormat.GetDefaultTheme(), null, null, null, 0);
    track.track({}, 40, 40);
    const shape = track.getShape(false, AscTest.DrawingDocument, null);
    shape.setBDeleted(false);
    shape.setParent(slide);
    if (group) group.addToSpTree(0, shape);
    else slide.addToSpTreeToPos(slide.cSld.spTree.length, shape);
    return shape;
  }

  const jump = 'ppaction://hlinksldjumpslide';
  const shape = rectangle(slides[0]);
  const link = new AscFormat.CT_Hyperlink();
  link.id = jump + 1;
  shape.getCNvProps().setHlinkClick(link);
  const text = rectangle(slides[4]);
  if (!text.getDocContent()) text.createTextBody();
  function textLink(paragraph) {
    const item = new AscCommonWord.ParaHyperlink();
    const label = new AscCommonWord.ParaRun(paragraph, false);
    label.AddText('Go to B');
    item.AddToContent(0, label);
    paragraph.AddToContent(0, item);
    item.SetValue(jump + 1);
    return item;
  }
  const hyperlink = textLink(text.getDocContent().Content[0]);
  const group = new AscFormat.CGroupShape();
  group.setParent(slides[3]);
  group.setBDeleted(false);
  slides[3].addToSpTreeToPos(0, group);
  const inner = new AscFormat.CGroupShape();
  inner.setBDeleted(false);
  group.addToSpTree(0, inner);
  const nested = rectangle(slides[3], inner);
  nested.getCNvProps().setHlinkClick(link.createDuplicate());
  const frame = presentation.Create_TableGraphicFrame(2, 1, slides[3], null, 100, 20, 0, 0);
  slides[3].addToSpTreeToPos(1, frame);
  const table = frame.graphicObject;
  const cell = table.Content[0].Get_Cell(1);
  const inTable = textLink(cell.Content.Content[0]);
  AscCommon.History.Clear();

  function order() {
    return presentation.Slides.map(function (slide) {
      return 'ABCDE'[slides.indexOf(slide)] || '*';
    }).join('');
  }

  function comments() {
    presentation.CalculateComments();
    return presentation.Slides.map(function (slide) {
      return slide.writecomments.map(function (item) {
        return item.Data.m_sText;
      });
    });
  }

  function savedTarget(drawing = shape) {
    const writer = new AscCommon.CBinaryFileWriter();
    let targetFile = null;
    writer._WriteString2 = function (type, value) {
      if (type === 0) targetFile = value;
    };
    writer.Write_Hyperlink2(drawing.getCNvProps().hlinkClick);
    return targetFile;
  }

  function links() {
    return [shape.getCNvProps().hlinkClick.id, hyperlink.GetValue()];
  }

  function copiedLinks() {
    const a = presentation.Slides[0].cSld.spTree.find(s => s.getCNvProps().hlinkClick);
    const e = presentation.Slides[1].cSld.spTree.find(s => s.getDocContent() &&
      s.getDocContent().Content[0].Content.some(i => i instanceof AscCommonWord.ParaHyperlink));
    const item = e.getDocContent().Content[0].Content.find(i => i instanceof AscCommonWord.ParaHyperlink);
    return [a !== shape, item !== hyperlink, a.getCNvProps().hlinkClick.id, item.GetValue(), savedTarget(a)];
  }
`);

function check(step, expected) {
  same(step + ' order', run('order()'), expected);
  // A star is the new slide in the Ctrl-drag case. Links still target the original B.
  const comments = [...expected].map(letter => (letter === 'B' || letter === '*') ? ['Review B'] : []);
  same(step + ' comments for the writer', run('comments()'), comments);
  const link = 'ppaction://hlinksldjumpslide' + expected.indexOf('B');
  same(step + ' shape and text links', run('links()'), [link, link]);
  same(step + ' nested group link', run('nested.getCNvProps().hlinkClick.id'), link);
  same(step + ' table link', run('inTable.GetValue()'), link);
  same(step + ' serialized target', run('savedTarget()'), 'slide' + (expected.indexOf('B') + 1) + '.xml');
}

same('table link outside active cell', run('table.CurCell === table.Content[0].Get_Cell(0)'), true);
check('original', 'ABCDE');
const commentId = run('comment.Get_Id()');
run('events.length = 0');
run('presentation.shiftSlides(3, [1], false)');
check('drag B after C', 'ACBDE');
same('refresh the comment once', run('events'), [['remove', commentId], ['add', commentId]]);
same('comment visible after drag', run('Array.from(visible)'), [[commentId, 'Review B']]);
run('presentation.Document_Undo()');
check('undo', 'ABCDE');
run('presentation.Document_Redo()');
check('redo', 'ACBDE');
run('presentation.Document_Undo()');
run('presentation.shiftSlides(4, [1, 2], false)');
check('drag B and C after D', 'ADBCE');
run('presentation.Document_Undo()');
run('presentation.shiftSlides(5, [1, 3], false)');
check('drag B and D after E', 'ACEBD');
run('presentation.Document_Undo()');
run('presentation.shiftSlides(0, [1], true)');
check('copy B before A', '*ABCDE');
run('presentation.Document_Undo()');
check('undo copy', 'ABCDE');

function checkCopiedLinks(step) {
  const target = 'ppaction://hlinksldjumpslide3';
  same(step + ' order', run('order()'), '**ABCDE');
  same(step + ' original links', run('links()'), [target, target]);
  same(step + ' copied links', run('copiedLinks()'), [true, true, target, target, 'slide4.xml']);
}

run('presentation.shiftSlides(0, [0, 4], true)');
checkCopiedLinks('copy A and E before A');
run('presentation.Document_Undo()');
check('undo copy with links', 'ABCDE');
run('presentation.Document_Redo()');
checkCopiedLinks('redo copy with links');
run('presentation.Document_Undo()');
run('presentation.deleteSlides([slides[0]])');
same('deleting A shifts the target of the text link', run('hyperlink.GetValue()'), 'ppaction://hlinksldjumpslide0');
run('presentation.Document_Undo()');
check('undo deletion before B', 'ABCDE');
run('editor.WordControl.GoToPage(0)');
run('presentation.addNextSlide(0)');
same('inserting a slide before B', run('links()'), Array(2).fill('ppaction://hlinksldjumpslide2'));
run('presentation.Document_Undo()');
check('undo insertion', 'ABCDE');

function checkMoveCommand(command, expected) {
  run('editor.WordControl.GoToPage(1)');
  run(command);
  check(command, expected);
  // A later action must not own the link rewrites from the move.
  run('editor.WordControl.GoToPage(4)');
  run('presentation.addNextSlide(0)');
  same('append after ' + command, run('order()'), expected + '*');
  same('links after append', run('links()'), Array(2).fill('ppaction://hlinksldjumpslide' + expected.indexOf('B')));
  run('presentation.Document_Undo()');
  check('undo append after ' + command, expected);
  run('presentation.Document_Undo()');
  check('undo ' + command, 'ABCDE');
  run('presentation.Document_Redo()');
  check('redo ' + command, expected);
  run('presentation.Document_Undo()');
}

checkMoveCommand('presentation.moveSelectedSlidesToStart()', 'BACDE');
checkMoveCommand('presentation.moveSelectedSlidesToEnd()', 'ACDEB');
same('visible before deletion', run('visible.has(comment.Get_Id())'), true);
run('presentation.deleteSlides([target])');
same('hidden after deletion', run('visible.has(comment.Get_Id())'), false);
same('intentional deletion', run('order()'), 'ACDE');
same('removed comment', run('target.slideComments.comments.length'), 0);
run('presentation.Document_Undo()');
check('undo delete', 'ABCDE');

// A link action and an external URL must never be interpreted as slide numbers.
const controls = [
  'https://example.org/slide1',
  ...['first', 'last', 'next', 'previous'].map(name => 'ppaction://hlinkshowjump?jump=' + name + 'slide'),
];
run(`
  const controlShapes = ${JSON.stringify(controls)}.map(function (id) {
    const drawing = rectangle(slides[3]);
    const action = new AscFormat.CT_Hyperlink();
    action.id = id;
    drawing.getCNvProps().setHlinkClick(action);
    return drawing;
  });
  const stationary = slides[3].slideComments;
  const second = new AscCommon.CComment(stationary, new AscCommon.CCommentData());
  second.Data.m_sText = 'Review D';
  second.setPosition(20, 20);
  stationary.addComment(second);
  AscCommon.History.Clear();
`);

function checkControls(step) {
  same(step + ' other actions', run('controlShapes.map(s => s.getCNvProps().hlinkClick.id)'), controls);
  same(step + ' comment on D', run('stationary.comments.map(c => c.Data.m_sText)'), ['Review D']);
  same(step + ' original comment', run('target.slideComments.comments[0] === comment'), true);
  same(step + ' original comment count', run('target.slideComments.comments.length'), 1);
}

run('presentation.shiftSlides(2, [1], false)');
same('no change in order', run('order()'), 'ABCDE');
checkControls('same position');
run('presentation.shiftSlides(3, [1], false)');
checkControls('move');
run('presentation.shiftSlides(0, [2], true)');
same('copy has an independent comment', run(`
  presentation.Slides[0].slideComments.comments.length === 1 &&
  presentation.Slides[0].slideComments.comments[0].Id !== comment.Id
`), true);
checkControls('copy');
finish();
