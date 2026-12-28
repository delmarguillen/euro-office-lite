// Run with the sdkjs patches applied. Exercise the presentation model and
// history with the slide editor's test doubles for the window and drawing.
import { makeReport, openSlideEditor } from './sdkjs-word-test-harness.mjs';

const run = openSlideEditor(process.argv[2] || undefined);
const { same, finish } = makeReport();

run(`
  editor.WordControl.m_oLogicDocument = presentation;
  editor.getLogicDocument = editor.private_GetLogicDocument;
  presentation.DrawingDocument.UpdateThumbnailsAttack = function () {};
  editor.sync_AddComment = function () {};
  editor.sync_RemoveComment = function () {};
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

  function rectangle(slide) {
    const track = new AscFormat.NewShapeTrack('rect', 0, 0, AscFormat.GetDefaultTheme(), null, null, null, 0);
    track.track({}, 40, 40);
    const shape = track.getShape(false, AscTest.DrawingDocument, null);
    shape.setBDeleted(false);
    shape.setParent(slide);
    slide.addToSpTreeToPos(slide.cSld.spTree.length, shape);
    return shape;
  }

  const jump = 'ppaction://hlinksldjumpslide';
  const shape = rectangle(slides[0]);
  const link = new AscFormat.CT_Hyperlink();
  link.id = jump + 1;
  shape.getCNvProps().setHlinkClick(link);
  const text = rectangle(slides[4]);
  if (!text.getDocContent()) text.createTextBody();
  const paragraph = text.getDocContent().Content[0];
  const hyperlink = new AscCommonWord.ParaHyperlink();
  const label = new AscCommonWord.ParaRun(paragraph, false);
  label.AddText('Go to B');
  hyperlink.AddToContent(0, label);
  paragraph.AddToContent(0, hyperlink);
  hyperlink.SetValue(jump + 1);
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

  function savedTarget() {
    const writer = new AscCommon.CBinaryFileWriter();
    let targetFile = null;
    writer._WriteString2 = function (type, value) {
      if (type === 0) targetFile = value;
    };
    writer.Write_Hyperlink2(shape.getCNvProps().hlinkClick);
    return targetFile;
  }

  function links() {
    return [shape.getCNvProps().hlinkClick.id, hyperlink.GetValue()];
  }
`);

function check(step, expected) {
  same(step + ' order', run('order()'), expected);
  // A star is the new slide in the Ctrl-drag case. Links still target the original B.
  const comments = [...expected].map(letter => (letter === 'B' || letter === '*') ? ['Review B'] : []);
  same(step + ' comments for the writer', run('comments()'), comments);
  const link = 'ppaction://hlinksldjumpslide' + expected.indexOf('B');
  same(step + ' shape and text links', run('links()'), [link, link]);
  same(step + ' serialized target', run('savedTarget()'), 'slide' + (expected.indexOf('B') + 1) + '.xml');
}

check('original', 'ABCDE');
run('presentation.shiftSlides(3, [1], false)');
check('drag B after C', 'ACBDE');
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
run('presentation.deleteSlides([slides[0]])');
same('deleting A shifts the target of the text link', run('hyperlink.GetValue()'), 'ppaction://hlinksldjumpslide0');
run('presentation.Document_Undo()');
check('undo deletion before B', 'ABCDE');
run('editor.WordControl.GoToPage(0)');
run('presentation.addNextSlide(0)');
same('inserting a slide before B', run('links()'), Array(2).fill('ppaction://hlinksldjumpslide2'));
run('presentation.Document_Undo()');
check('undo insertion', 'ABCDE');
run('AscCommon.History.Create_NewPoint(AscDFH.historydescription_Presentation_MoveSlidesToStart)');
run('presentation.moveSlides([1], 0)');
run('presentation.Recalculate()');
check('move to start', 'BACDE');
run('presentation.Document_Undo()');
check('undo move to start', 'ABCDE');
run('presentation.deleteSlides([target])');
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
