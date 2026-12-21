// Read all three surfaces in a single editor session. Probe polling only
// reads progress after the first call, so a mismatch cannot restart the test.
function (args, editor, win, need) {
  var doc = win.document;
  var metric = need(win, "Common.Utils.Metric");
  var history = need(win, "AscCommon.History");
  var app = need(win, "DE");
  if (win.__eoLiveLayout) return win.__eoLiveLayout;
  var lines = win.__eoLiveLayout = ["started"];
  var names = ["numIndentsLeft", "numIndentsRight", "numSpacingBefore", "numSpacingAfter"];
  var ids = ["indent-left", "indent-right", "spacing-before", "spacing-after"];

  function visible(el) {
    return el && el.offsetWidth && el.offsetHeight && win.getComputedStyle(el).visibility === "visible";
  }

  function paint() {
    return new Promise(function (resolve) {
      win.requestAnimationFrame(function () { win.requestAnimationFrame(resolve); });
    });
  }

  async function waitFor(label, read) {
    var until = Date.now() + 3500;
    do {
      await paint();
      var result = read();
      if (result) return result;
    } while (Date.now() < until);
    throw new Error("waiting for " + label);
  }

  function find(selector) {
    return Array.from(doc.querySelectorAll(selector)).find(visible);
  }

  async function click(selector) {
    var el = await waitFor(selector, function () { return find(selector); });
    el.click();
  }

  async function preferences(unit) {
    app.getController("LeftMenu").leftMenu.showMenu("file:opts");
    var checkbox = await waitFor("spacing preference", function () {
      return find("#fms-chb-spacing-pt [role=checkbox]");
    });
    if (checkbox.getAttribute("aria-checked") !== "true") checkbox.click();
    if (metric.getCurrentMetric() !== unit) {
      doc.getElementById("fms-cmb-unit").scrollIntoView({ block: "center" });
      await click("#fms-cmb-unit .dropdown-toggle");
      await click('#fms-cmb-unit li[data-value="' + unit + '"] a');
    }
    await click("#panel-settings .btn.primary");
    await waitFor("applied units", function () {
      return metric.getCurrentMetric() === unit && metric.getSpacingMetric() === 1 && !visible(checkbox);
    });
    await click("#layout");
  }

  function value(input, suffix) {
    if (!visible(input)) return null;
    var rect = input.getBoundingClientRect();
    if (doc.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2) !== input)
      return null;
    var text = input.value.trim();
    if (!text.endsWith(" " + suffix)) return "wrong unit: " + text;
    var number = text.slice(0, -suffix.length).trim().replace(",", ".");
    return /^-?\d+(\.\d+)?$/.test(number) ? Number(number) : "invalid: " + text;
  }

  async function sample(view, unit) {
    var previous;
    var current = await waitFor(view + " fields", function () {
      var toolbar = app.getController("Toolbar").getView();
      var fields = names.map(function (name, i) {
        var input = view === "layout" ? toolbar[name].$input[0] :
          find("#" + view + "-spin-" + ids[i] + " input");
        return value(input, i < 2 ? unit : "pt");
      });
      var result = fields.includes(null) ? "" : fields.join(",");
      var stable = result && previous === result;
      previous = result;
      return stable && result;
    });
    lines.push(unit + "." + view + "=" + current);
  }

  function checkHistory() {
    if (editor.asc_getCanUndo() || history.Index !== -1 || history.Points.length !== 0)
      throw new Error("undo history changed");
  }

  async function run() {
    checkHistory();
    for (var unit = 0; unit < 3; unit++) {
      await preferences(unit);
      var label = ["cm", "pt", '"'][unit];
      if (!find("#paragraph-advanced-link")) {
        var menu = app.getController("RightMenu");
        var button = menu._settings[win.Common.Utils.documentSettingsType.Paragraph].btn.el;
        (button.querySelector("button") || button).click();
      }
      await sample("layout", label);
      await sample("paragraph", label);
      await click("#paragraph-advanced-link");
      await sample("paragraphadv", label);
      await click('.dlg-btn[result="cancel"]');
      await waitFor("dialog close", function () { return !find("#paragraphadv-spin-indent-left input"); });
      checkHistory();
    }
    lines.push("undo=unchanged");
  }
  run().catch(function (error) { lines.push("failed: " + error.message); });
  return lines;
}
