// Called only in the disposable layout profile. Seed the preference before
// restart and inspect the visible fields before any change of selection.
function (args, editor, win, need) {
  var metric = need(win, "Common.Utils.Metric");
  if (args[1] !== "inch" && args[1] !== "pt") throw new Error("unexpected unit");
  var unit = args[1] === "inch" ? 2 : 1;
  var names = ["numIndentsLeft", "numIndentsRight", "numSpacingBefore", "numSpacingAfter"];
  if (args[0] === "seed") {
    var storage = win.Common.localStorage;
    storage.setItem("de-settings-unit", String(unit));
    storage.setItem("de-settings-spacing-pt", "1");
    storage.save();
    return "OK preferences";
  }
  if (metric.getCurrentMetric() !== unit || metric.getSpacingMetric() !== 1)
    throw new Error("wrong startup units");
  if (args[0] === "show") {
    var tab = win.document.getElementById("layout");
    if (!tab || !tab.offsetWidth) throw new Error("missing Layout tab");
    tab.click();
    return "OK Layout";
  }
  if (args[0] !== "read") throw new Error("unexpected layout step");
  var toolbar = need(win, "DE").getController("Toolbar").getView();
  return names.map(function (name, index) {
    var field = toolbar[name].$input[0];
    if (!field.offsetWidth || !field.offsetHeight || win.getComputedStyle(field).visibility !== "visible")
      throw new Error("hidden Layout field");
    // Independent of the application's conversion and formatting helpers.
    var label = index < 2 && unit === 2 ? '"' : "pt";
    var value = field.value.trim();
    if (!value.endsWith(" " + label)) throw new Error("wrong visible unit");
    var number = value.slice(0, -label.length).trim().replace(",", ".");
    if (!/^-?\d+(\.\d+)?$/.test(number)) throw new Error("unexpected measurement");
    return name + "=" + Number(number);
  });
}
