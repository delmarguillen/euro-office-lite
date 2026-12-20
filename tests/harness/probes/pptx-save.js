// Only the synthetic single-text-box case. Return categories, never page text.
function (args, editor, win, need) {
  var slides = need(editor, "WordControl.m_oLogicDocument.Slides");
  if (slides.length !== 1) throw new Error("expected one slide");
  var shapes = slides[0].cSld.spTree;
  if (shapes.length !== 1) throw new Error("expected one shape");
  var content = shapes[0].getDocContent().Content;
  // GetText includes the paragraph terminator. Keep all other whitespace.
  var text = content.length === 1 ? content[0].GetText().replace(/\r\n$/, "") : "";
  var original = "Harness slide text";
  var expected = original + args[1];
  var state = "other";
  if (text === original) state = "unchanged";
  else if (text === expected) state = "complete";
  else if (text.indexOf(original) === 0 && expected.indexOf(text) === 0) state = "partial";

  // Observe only the save shortcut in this disposable editor. Never consume it.
  if (args[0] === "before") {
    win.__harnessPptxSave = "armed";
    win.addEventListener("keydown", function (event) {
      if (event.isTrusted && event.ctrlKey && !event.shiftKey && !event.altKey &&
          !event.metaKey && event.key.toLowerCase() === "s") {
        win.__harnessPptxSave = "seen";
      }
    }, true);
  }
  var focus = win.document.hasFocus() ? "focused" : "blurred";
  return [state, focus, win.__harnessPptxSave || "missing"].join(" ");
}
