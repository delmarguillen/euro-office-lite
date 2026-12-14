// Runs the spreadsheet editor of src/sdkjs in a node vm with its sheet view,
// for the scripts/test-sdkjs-*.mjs checks that need what the view computes:
// the visible range, the position of columns and rows, the pages of a sheet
// and the answer to "what is under the pointer". It loads the files
// configs/cell.json lists on stubs for the browser objects and opens a
// workbook as the qunit tests in src/sdkjs/tests/cell do.
//
// The model, the history, the page layout (WorksheetView.calcPagesPrint) and
// the hit test are real, and so are a scroll and a zoom of the sheet. Fonts
// and drawing are not: every character measures 7 px and every line 15 px,
// the canvases have a size and nothing is painted on them. The page break
// preview computes its pages while it paints the grid, so a check calls
// refreshPages() where the editor would repaint.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';

const defaultRoot = fileURLToPath(new URL('../src/sdkjs/', import.meta.url));

// An object that has every property and can be called or constructed: enough
// for the DOM and canvas calls the files make while loading.
function anything() {
  const target = function () {
    return anything();
  };
  return new Proxy(target, {
    get(object, property) {
      if (property === Symbol.toPrimitive) return () => 0;
      if (property === 'toString' || property === 'valueOf') return () => '';
      if (property === 'length') return 0;
      if (!(property in object)) object[property] = anything();
      return object[property];
    },
    construct() {
      return anything();
    },
  });
}

function makeContext() {
  const context = {
    console,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    document: anything(),
    jQuery: anything(),
    $: anything(),
    navigator: { userAgent: 'node', platform: 'Linux', language: 'en', languages: ['en'], appVersion: '' },
    location: { href: 'http://localhost/', search: '', protocol: 'http:', hostname: 'localhost', origin: 'http://localhost' },
    devicePixelRatio: 1,
    Image: function () {},
    XMLHttpRequest: function () {},
    FileReader: function () {},
    Blob: function () {},
    Worker: function () {},
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
    addEventListener() {},
    removeEventListener() {},
    getComputedStyle: () => anything(),
    requestAnimationFrame: () => 0,
    postMessage() {},
  };
  context.window = context;
  context.self = context;
  context.parent = context;
  context.top = context;
  vm.createContext(context);
  return context;
}

// Stubs and start-up. window.viewSize is the size of the sheet canvas in px.
const START_UP = `
  // The view reads its size from the editor element and from its canvases.
  function sizedElement(width, height) {
    var element = document.createElement('div');
    element.offsetWidth = element.clientWidth = element.width = width;
    element.offsetHeight = element.clientHeight = element.height = height;
    return element;
  }
  var canvases = {};
  document.getElementById = function (id) {
    if (!canvases[id]) canvases[id] = sizedElement(window.viewSize.width, window.viewSize.height);
    return canvases[id];
  };
  AscCommon.calculateCanvasSize = function () {};

  Asc.spreadsheet_api.prototype._init = function () {};
  Asc.spreadsheet_api.prototype._loadFonts = function (fonts, callback) { callback(); };
  AscCommon.baseEditorsApi.prototype._onEndLoadSdk = function () {};
  Asc.ReadDefTableStyles = function () {};

  // The measurer: 7 px is the digit width of Calibri 11, the default font.
  AscCommonExcel.WorkbookView.prototype._calcMaxDigitWidth = function () {
    this.model.maxDigitWidth = this.maxDigitWidth = 7;
    this.defaults.worksheetView.cells.padding = 2;
    this.model.paddingPlusBorder = 5;
  };
  Asc.DrawingContext.prototype.setFont = function () { return this; };
  AscCommonExcel.StringRender.prototype.measureString = function (text) {
    var width = 7 * String(text || '').length;
    this.lines = [{ d: 3, th: 15, bl: 12, tw: width, beg: 0, end: 0 }];
    return new Asc.TextMetrics(width, 15, 15, 12, 3);
  };

  // No painting, and no drawing objects on the sheet. A scroll paints the
  // headers and cells it uncovers and a zoom resizes the canvas of the drawings.
  AscCommonExcel.WorksheetView.prototype.draw = function () {};
  AscCommonExcel.WorksheetView.prototype._drawSelection = function () {};
  AscCommonExcel.WorksheetView.prototype._drawCellsAndBorders = function () {};
  Asc.DrawingContext.prototype.fillText = function () { return this; };
  AscCommonExcel.WorksheetView.prototype._prepareDrawingObjects = function () {
    this.objectRender = new AscFormat.DrawingObjects();
    this.objectRender.checkCursorPlaceholder = function () { return null; };
    this.objectRender.checkCursorDrawingObject = function () { return null; };
    this.objectRender.selectedGraphicObjectsExists = function () { return false; };
    this.objectRender.changeZoom = function () {};
  };
  AscCommonExcel.WorkbookView.prototype.showWorksheet = function () {};
  AscCommonExcel.WorkbookView.prototype.restoreFocus = function () {};
  AscCommonExcel.WorkbookView.prototype.recalculateDrawingObjects = function () {};
  AscCommonExcel.WorkbookView.prototype._onWSSelectionChanged = function () {};

  var api = new Asc.spreadsheet_api({'id-view': 'editor_sdk'});
  api.FontLoader = { LoadDocumentFonts: function () {} };
  window.Asc.editor = api;
  AscCommon.g_oTableId.init();
  api._onEndLoadSdk();
  api.isOpenOOXInBrowser = false;
  api.OpenDocumentFromBin(null, window.workbookData || AscCommon.getEmpty());
  api.initCollaborativeEditing({});
  api.HtmlElement = sizedElement(window.viewSize.width, window.viewSize.height);
  api.wb = new AscCommonExcel.WorkbookView(api.wbModel, api.controller, api.handlers, api.HtmlElement,
    api.topLineEditorElement, api, api.collaborativeEditing, api.fontRenderingMode);
  api.wbModel.handlers.add('getSelectionState', function () { return null; });
`;

// Helpers that run inside the vm, on the active sheet.
const HELPERS = `
  function ws() { return api.wbModel.getActiveWs(); }
  function view() { return api.wb.getWorksheet(); }
  // The pages of the page break preview, as painting the grid computes them.
  function refreshPages() { view().pagesModeData = view()._getPagesModeData(); }
  function pageNames() {
    refreshPages();
    return view().pagesModeData.printPages.map(function (item) { return item.page.pageRange.getName(); });
  }
  // Canvas px of the left edge of a column and of the top edge of a row.
  function columnLeft(col) { return view()._getColLeft(col) - view()._getColLeft(view().visibleRange.c1) + view().cellsLeft; }
  function rowTop(row) { return view()._getRowTop(row) - view()._getRowTop(view().visibleRange.r1) + view().cellsTop; }
`;

// Loads the editor and returns a function that runs code in it. A fresh vm
// per call, as a new editor session: data is a workbook from
// asc_nativeGetFile, or nothing for an empty one. desktop loads the files of
// the desktop editor too, as the app does: they save through
// window.AscDesktopEditor, which the check provides.
export function openCellEditor({ sdkjsRoot = defaultRoot, data = null, width = 1400, height = 1400, desktop = false } = {}) {
  const context = makeContext();
  context.workbookData = data;
  context.viewSize = { width, height };
  const config = JSON.parse(readFileSync(path.join(sdkjsRoot, 'configs/cell.json'), 'utf8')).sdk;
  // The order of scripts/generate-sdk-bundle.sh.
  const desktopMin = desktop ? config.desktop.min : [];
  const desktopCommon = desktop ? config.desktop.common : [];
  const sdk = [...config.min, ...desktopMin, ...config.common, ...desktopCommon];
  const files = ['vendor/polyfill.js', 'vendor/xregexp-all-min.js', 'common/applyDocumentChanges.js', ...sdk];
  for (const file of files) {
    vm.runInContext(readFileSync(path.join(sdkjsRoot, file), 'utf8'), context, { filename: file });
  }
  vm.runInContext(START_UP + HELPERS, context);
  return (code) => vm.runInContext(code, context);
}
