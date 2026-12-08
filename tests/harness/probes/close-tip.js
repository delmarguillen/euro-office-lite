// close-tip.js: for `do`. Presses the button of every tip the editor shows
// over the document, such as "New: GIF playback in slideshow mode" in the
// presentation editor of a fresh profile, which takes the keys that follow.
// The button is found by its class, not by its label, which follows the
// language of the editor. Answers OK and how many it pressed.
function (args, editor, win, need) {
  if (!win) return "OK tips=0 no editor";
  var pressed = 0;
  win.document.querySelectorAll(".synch-tip-root .btn-div").forEach(function (button) {
    if (button.offsetParent === null) return;
    button.click();
    pressed++;
  });
  return "OK tips=" + pressed;
}
