// Insert once, even if the harness repeats a probe before the view has settled.
function (args, editor, win, need) {
  if (win.tableInsertionStarted) return "OK already inserted";
  var insert = need(editor, "asc_insertCellsInTable");
  var left = need(win, "Asc.c_oAscInsertOptions.InsertTableColLeft");
  need(editor, "asc_findCell").call(editor, "B1:E4");
  win.tableInsertionStarted = true;
  insert.call(editor, "Items", left);
  return "OK four table columns requested";
}
