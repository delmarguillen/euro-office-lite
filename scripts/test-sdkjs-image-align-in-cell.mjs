// Checks where src/sdkjs, with the sdkjs patches applied, puts a floating
// image whose position is aligned to the page (wp:positionH/wp:positionV
// relativeFrom="page" with wp:align) when it is anchored in a table cell. In
// compatibility mode 15 an image in a cell is laid out in the cell
// (ParaDrawing.IsLayoutInCell), and an offset from the page already counts from
// the cell's corner; an alignment counts from the same corner.
//
// The page is 200 x 300 mm with margins of 20 (left, right) and 30 (top,
// bottom). A paragraph comes first, then a table of two columns, 60 and 100 mm
// wide; the image, 20 x 10 mm, is in the second cell. The limits the editor
// gives that cell (CDocumentContent.Get_PageLimits) start at x 80 and
// y 50.177 and are 100 wide and 219.823 high: down to the bottom margin.
// Positions are in mm, rounded to 0.001.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-image-align-in-cell.mjs [path/to/sdkjs]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { makeReport, openWordEditor } from './sdkjs-word-test-harness.mjs';

const { same, finish } = makeReport();
const run = openWordEditor(process.argv[2]);

run(`
  var sectPr = doc.GetFinalSectPr();
  sectPr.SetPageSize(200, 300);
  sectPr.SetPageMargins(20, 30, 20, 30);

  var WRAP = { none: WRAPPING_TYPE_NONE, square: WRAPPING_TYPE_SQUARE };
  var MODE = { 14: AscCommon.document_compatibility_mode_Word14, 15: AscCommon.document_compatibility_mode_Word15 };

  // A floating 20 x 10 mm image at the start of the paragraph.
  function addImage(p, wrapName) {
    var drawing = AscTest.CreateImage(20, 10);
    var run = new AscWord.CRun();
    p.AddToContent(0, run);
    run.AddToContent(0, drawing);
    drawing.Set_DrawingType(drawing_Anchor);
    drawing.Set_WrappingType(WRAP[wrapName]);
    drawing.Set_BehindDoc(false);
    return drawing;
  }
  // A number is an offset (wp:posOffset), a name an alignment (wp:align).
  function placeOnPage(drawing, h, v) {
    if ('number' === typeof h)
      drawing.Set_PositionH(Asc.c_oAscRelativeFromH.Page, false, h);
    else
      drawing.Set_PositionH(Asc.c_oAscRelativeFromH.Page, true, Asc.c_oAscAlignH[h]);
    if ('number' === typeof v)
      drawing.Set_PositionV(Asc.c_oAscRelativeFromV.Page, false, v);
    else
      drawing.Set_PositionV(Asc.c_oAscRelativeFromV.Page, true, Asc.c_oAscAlignV[v]);
  }
  function newDocument() {
    AscTest.ClearDocument();
    sectPr.Set_Header_Default(null);
    addParagraph('Title');
  }
  function paragraphInCell() {
    var table = AscTest.CreateTable(1, 2, [60, 100]);
    doc.PushToContent(table);
    var cell = table.GetRow(0).GetCell(1).GetContent();
    var p = cell.GetElement(0);
    addText(p, 'Cell');
    addParagraph('After');
    return p;
  }
  // The test editor is not a document editor (editor.isDocumentEditor), so the
  // content of a new header does not get the document as the editor's own do.
  function paragraphInHeader() {
    var content = AscTest.CreateDefaultHeader(sectPr);
    content.LogicDocument = doc;
    content.DrawingObjects = doc.DrawingObjects;
    var p = content.GetElement(0);
    addText(p, 'Header');
    return p;
  }
  function anchorParagraph(where) {
    if ('cell' === where)
      return paragraphInCell();
    if ('header' === where)
      return paragraphInHeader();
    return addParagraph('Body');
  }
  function round(value) { return Math.round(value * 1000) / 1000; }
  // [X, Y] of the image after the layout. mode is 15 when null; layoutInCell is left as it is when null.
  function position(where, wrapName, h, v, mode, layoutInCell) {
    AscTest.SetCompatibilityMode(MODE[null == mode ? 15 : mode]);
    newDocument();
    var drawing = addImage(anchorParagraph(where), wrapName);
    if (null != layoutInCell)
      drawing.Set_LayoutInCell(layoutInCell);
    placeOnPage(drawing, h, v);
    recalculate();
    return [round(drawing.X), round(drawing.Y)];
  }
`);

function position(...args) {
  return run(`position.apply(null, ${JSON.stringify(args)})`);
}

// The case of the defect: Word puts the image in the cell's top left corner.
same('cell, no wrap, left/top: the cell corner', position('cell', 'none', 'Left', 'Top'), [80, 50.177]);
same('cell, square wrap, left/top: the cell corner', position('cell', 'square', 'Left', 'Top'), [80, 50.177]);

// The other alignments, from the cell's limits.
same('cell, no wrap, center/center', position('cell', 'none', 'Center', 'Center'), [120, 155.089]);
same('cell, no wrap, right/bottom', position('cell', 'none', 'Right', 'Bottom'), [160, 260]);
same('cell, square wrap, center/center', position('cell', 'square', 'Center', 'Center'), [120, 155.089]);
same('cell, square wrap, right/bottom', position('cell', 'square', 'Right', 'Bottom'), [160, 260]);

// An offset of 0 already counts from the cell: unchanged, and the same as left/top.
same('cell, no wrap, offset 0', position('cell', 'none', 0, 0), [80, 50.177]);
same('cell, square wrap, offset 0', position('cell', 'square', 0, 0), [80, 50.177]);

// Outside a table the limits start at the page corner: unchanged.
same('body, left/top', position('body', 'none', 'Left', 'Top'), [0, 0]);
same('body, center/center', position('body', 'none', 'Center', 'Center'), [90, 145]);
same('body, right/bottom', position('body', 'none', 'Right', 'Bottom'), [180, 290]);
same('header, left/top', position('header', 'none', 'Left', 'Top'), [0, 0]);
same('header, right/bottom', position('header', 'none', 'Right', 'Bottom'), [180, 290]);

// Mode 14 with layoutInCell 0 and no wrap: laid out on the page limits, unchanged.
same('cell, mode 14, layoutInCell 0, left/top', position('cell', 'none', 'Left', 'Top', 14, false), [0, 0]);
same('cell, mode 14, layoutInCell 0, right/bottom', position('cell', 'none', 'Right', 'Bottom', 14, false), [180, 290]);

finish();
