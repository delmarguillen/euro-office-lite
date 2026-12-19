// Read the live editor's model. No paths, tokens or expected values as inputs.
function (args, editor, win, need) {
  if (args[0] === "xlsx") {
    var model = need(editor, "wb").getWorksheet().model;
    var cell = model.getRange2("B1");
    return [model.getRange2("A1").getValueWithFormat(),
            cell.isFormula() ? cell.getFormula() : "constant",
            cell.getValueWithFormat(), model.getRange2("C1").getValueWithFormat()];
  }
  var slides = need(editor, "WordControl.m_oLogicDocument.Slides");
  if (slides.length !== 1) throw new Error("expected one slide");
  var shapes = slides[0].cSld.spTree;
  if (shapes.length !== 1 || !shapes[0].isPlaceholder()) throw new Error("expected one placeholder");
  var title = shapes[0];
  return [String(title.getPlaceholderType()), String(need(win, "AscFormat.phType_title")),
          title.getDocContent().Content.map(function (p) { return p.GetText().trim(); }).join(" ")];
}
