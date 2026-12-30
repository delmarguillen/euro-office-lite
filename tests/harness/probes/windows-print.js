// Exercise the packaged editor and its Print function without a spooler.
// Capture the link's SDK payload before replaying it with recording IPC.
function (args, editor, win, need) {
  var app = need(win, "DE");
  var panel = app.getController("Print").printSettings;
  if (window.eoPrintProbe) return window.eoPrintProbe;

  var name = "Harness virtual printer";
  var desktop = need(win, "AscDesktopEditor");
  var shell = window.AscDesktopEditor;
  var framePrint = desktop.Print;
  var shellPrint = shell.Print;
  // Exercise the actual capture listener, not the function that it should
  // call. A synthetic event does not cover the OS keyboard path.
  if (!window.eoPrintKey) {
    var issued = 0;
    var key = new win.KeyboardEvent("keydown", {
      bubbles: true, cancelable: true, key: "p", code: "KeyP", ctrlKey: true
    });
    var intercept = function () { issued++; };
    try {
      desktop.Print = shell.Print = intercept;
      if (desktop.Print !== intercept || shell.Print !== intercept) throw Error("key guard");
      win.document.dispatchEvent(key);
    } finally {
      desktop.Print = framePrint;
      shell.Print = shellPrint;
    }
    if (!key.defaultPrevented || issued) {
      window.eoPrintProbe = ["shortcut blocked=" + key.defaultPrevented + ";jobs=" + issued];
      return window.eoPrintProbe;
    }
    window.eoPrintKey = true;
  }
  var link = panel.btnPrintSystemDialog && panel.btnPrintSystemDialog[0];
  if (!link || !link.getClientRects().length) return ["waiting for print panel"];
  var combo = panel.cmbPrinter;
  var selected = combo.getSelectedRecord;
  var requests = [];
  function capture(options) {
    requests.push(JSON.parse(options).nativeOptions);
  }
  try {
    desktop.Print = shell.Print = capture;
    if (desktop.Print !== capture || shell.Print !== capture) throw Error("cannot capture print");
    combo.getSelectedRecord = function () { return { value: name }; };
    link.click();
  } finally {
    combo.getSelectedRecord = selected;
    desktop.Print = framePrint;
    shell.Print = shellPrint;
  }
  var request = requests[0];
  if (requests.length !== 1 || !request || request.printer !== name || request.usesystemdialog !== true) {
    window.eoPrintProbe = ["missing system request with selected printer"];
    return window.eoPrintProbe;
  }

  var lines = ["shortcut=panel;jobs=0", "system-link=selected"];
  var dialogArgs;
  async function replay(label, options, outcome) {
    var calls = [];
    var failures = 0;
    async function record(cmd, params) {
      if (cmd === "list_printers") {
        calls.push("lookup");
        if (outcome === "empty") return "[]";
        if (outcome === "timeout") throw Error("lookup timed out");
        return JSON.stringify([{ Name: "Other" }, { Name: name, IsDefault: true }]);
      }
      if (cmd === "print_document") {
        if (outcome === "empty" || outcome === "timeout") calls.push("unexpected-pdf");
        return;
      }
      if (cmd === "print_to_printer") {
        var expected = label === "direct" ? "1" : undefined;
        if (params.pages !== expected) calls.push("unexpected-pages");
        calls.push("direct:" + params.printer);
        if (outcome === "error") throw Error("printer failed");
        return outcome || "ok";
      }
      if (cmd === "print_with_system_dialog") {
        dialogArgs = params;
        calls.push(params && params.requested ? "dialog" : "implicit");
        if (outcome === "error") throw Error("dialog failed");
        return outcome;
      } else calls.push(cmd);
    }
    // The bridge captures invoke at startup. Bind the original source to
    // a recorder here, without replacing Tauri's read-only IPC functions.
    var bind = Function("invoke", "_eoWriteEditorBin", "_eoTellPrintFailed",
      "return (" + framePrint.toString() + ")");
    var print = bind(record, async function () {}, async function () { failures++; });
    await print.call(desktop, JSON.stringify({ nativeOptions: options }));
    lines.push(label + "=" + calls.join(",") + ";errors=" + failures + ";busy=" + shell._isPrinting);
  }
  async function run() {
    for (var outcome of ["printed", "cancelled", "unavailable", "error"]) {
      await replay(outcome, request, outcome);
    }
    await replay("direct", { printer: name, usesystemdialog: false, pages: "1" });
    await replay("quick", { printer: name, quickPrint: true });
    await replay("direct-cancel", { printer: name, pages: "all" }, "cancelled");
    await replay("quick-error", { printer: name, quickPrint: true }, "error");
    await replay("no-queues", { quickPrint: true }, "empty");
    await replay("timeout", { quickPrint: true }, "timeout");
    await replay("retry", { quickPrint: true });
    // Each case starts a fresh process. Only the recorder saw print_document,
    // so Rust has no PDF to display or spool. Verify the actual IPC argument
    // reaches the explicit-request gate, without opening the native dialog.
    var ipc = window.__TAURI__.core.invoke;
    if (await ipc("print_with_system_dialog", {}) !== "unavailable") throw Error("implicit print gate");
    try {
      await ipc("print_with_system_dialog", dialogArgs);
      throw Error("explicit print gate was skipped");
    } catch (error) {
      if (String(error) !== "No printed PDF to open") throw error;
      lines.push("ipc=explicit-no-pdf");
    }
    window.eoPrintProbe = lines;
  }
  window.eoPrintProbe = ["running"];
  run().catch(function (e) { window.eoPrintProbe = ["failed: " + e.message]; });
  return window.eoPrintProbe;
}
