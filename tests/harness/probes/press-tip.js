// press-tip.js LABEL: presses the button of the tip the editor shows over the
// page, when its text is LABEL (a + for a space). The presentation editor of
// a fresh profile shows one: "New: GIF playback in slideshow mode", Got it.
function (args, editor, win, need) {
  var label = String(args[0] || "").replace(/\+/g, " ");
  if (!win) throw new Error("no editor frame in the page");
  var button = win.document.querySelector(".synch-tip-root .btn-div");
  if (!button) throw new Error("no tip with a button in the page");
  var text = button.textContent.trim();
  if (text !== label) throw new Error("the button of the tip is " + text + ", not " + label);
  button.click();
  return "OK " + label + " pressed";
}
