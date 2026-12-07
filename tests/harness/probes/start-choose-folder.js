// start-choose-folder.js documents|templates: for a `do`. Presses Choose of
// that default folder in the settings of the start screen, as a click does:
// the app then opens its folder dialog. It answers first and clicks after,
// so the answer is not held up by the dialog.
function (args, editor, win, need) {
  var kind = String(args[0] || "");
  if (kind !== "documents" && kind !== "templates") throw new Error("start-choose-folder.js takes documents or templates, not " + args[0]);
  var button = document.getElementById(kind + "-folder-choose");
  if (!button) throw new Error("no #" + kind + "-folder-choose in the page: this probe was written for another start screen");
  window.setTimeout(function () { button.click(); }, 300);
  return "OK Choose of the " + kind + " folder pressed";
}
