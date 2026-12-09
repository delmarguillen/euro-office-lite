// start-folders.js: the default folders the settings of the start screen
// show, as "documents.folder=PATH" and "templates.folder=PATH", PATH empty
// when none is set. It changes nothing.
function (args, editor, win, need) {
  var lines = [];
  ["documents", "templates"].forEach(function (kind) {
    var path = document.getElementById(kind + "-folder-path");
    if (!path) throw new Error("no #" + kind + "-folder-path in the page: this probe was written for another start screen");
    lines.push(kind + ".folder=" + (path.title || ""));
  });
  return lines;
}
