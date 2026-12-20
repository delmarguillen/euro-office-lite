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
    // The inputs can have their new values while Home is still on screen.
    var state = win.__eolLayoutProbe = { painted: false, previous: null };
    win.requestAnimationFrame(function () {
      win.requestAnimationFrame(function () { state.painted = true; });
    });
    return "OK Layout";
  }
  if (args[0] !== "read") throw new Error("unexpected layout step");
  var sample = win.__eolLayoutProbe;
  if (!sample || !sample.painted) throw new Error("waiting for Layout paint");
  var previous = sample.previous;
  sample.previous = null;
  var toolbar = need(win, "DE").getController("Toolbar").getView();
  var fields = names.map(function (name, index) {
    var field = toolbar[name].$input[0];
    if (!field.offsetWidth || !field.offsetHeight || win.getComputedStyle(field).visibility !== "visible")
      throw new Error("hidden Layout field");
    var rect = field.getBoundingClientRect();
    if (win.document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2) !== field)
      throw new Error("obscured Layout field");
    // Independent of the application's conversion and formatting helpers.
    var label = index < 2 && unit === 2 ? '"' : "pt";
    var value = field.value.trim();
    if (!value.endsWith(" " + label)) throw new Error("wrong visible unit");
    var number = value.slice(0, -label.length).trim().replace(",", ".");
    if (!/^-?\d+(\.\d+)?$/.test(number)) throw new Error("unexpected measurement");
    return name + "=" + Number(number);
  });
  // probe_page retries once a second. Compare consecutive visible samples.
  sample.previous = fields.join("\n");
  if (sample.previous !== previous) throw new Error("waiting for stable Layout fields");
  return fields;
}
