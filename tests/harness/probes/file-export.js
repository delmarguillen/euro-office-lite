// file-export.js FORMAT: for `do`. File > Export, then the tile of FORMAT (an
// x2t format id: 67 ODT, 259 ODS, 131 ODP, 513 PDF) in its panel, which
// web-apps calls Save Copy as. The OK of the question the spreadsheet editor
// asks before an ODS is pressed a moment later. Answers OK once pressed; the
// native dialog follows.
function (args, editor, win, need) {
  var format = String(args[0] || "");
  if (!/^[0-9]+$/.test(format)) throw new Error("file-export.js takes a format id, not " + args[0]);
  var app = win.DE || win.SSE || win.PE;
  if (!app || !app.getController) throw new Error("no editor application in the page");
  // showMenu("file:...") takes only word characters: the panel is named save-copy.
  var menuFile = need(app.getController("LeftMenu"), "leftMenu.menuFile");
  menuFile.show("save-copy");
  var tile = win.document.querySelector('#panel-savecopy .btn-doc-format[format="' + format + '"]');
  if (!tile || tile.offsetParent === null) throw new Error("the Export panel shows no tile for " + format);
  tile.click();
  win.setTimeout(function () {
    var ok = win.document.querySelector('.asc-window.alert button[result="ok"]');
    if (ok && ok.offsetParent !== null) ok.click();
  }, 1000);
  return "OK export to " + format + " pressed";
}
