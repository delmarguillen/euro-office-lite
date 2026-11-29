// Checks the columns src/sdkjs gives a workbook converted from an ODF
// spreadsheet, with the sdkjs patches applied: a column x2t wrote without a
// width is visible, with the default width, when the API is marked with
// eoOdfSource as bridge.js marks it, and stays hidden when it is not.
//
// The workbooks are tests/fixtures/ods-column-*.bin: what x2t 10.0.0.169
// writes for an ODS whose first column names no column style. The spreadsheet
// model runs in a node vm, started as scripts/test-sdkjs-cell-styles.mjs
// starts it.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-ods-column-width.mjs [path/to/sdkjs]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';

const sdkjsRoot = process.argv[2] || fileURLToPath(new URL('../src/sdkjs/', import.meta.url));
const fixtures = fileURLToPath(new URL('../tests/fixtures/', import.meta.url));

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

function loadSdkjs(context) {
  const config = JSON.parse(readFileSync(path.join(sdkjsRoot, 'configs/cell.json'), 'utf8')).sdk;
  const files = ['vendor/polyfill.js', 'vendor/xregexp-all-min.js', 'common/applyDocumentChanges.js', ...config.min, ...config.common];
  for (const file of files) {
    vm.runInContext(readFileSync(path.join(sdkjsRoot, file), 'utf8'), context, { filename: file });
  }
}

const START_UP = `
  Asc.spreadsheet_api.prototype._init = function () {};
  Asc.spreadsheet_api.prototype._loadFonts = function (fonts, callback) { callback(); };
  AscCommon.baseEditorsApi.prototype._onEndLoadSdk = function () {};
  Asc.ReadDefTableStyles = function () {};
  var api = new Asc.spreadsheet_api({'id-view': 'editor_sdk'});
  api.FontLoader = { LoadDocumentFonts: function () {} };
  window.Asc.editor = api;
  AscCommon.g_oTableId.init();
  api._onEndLoadSdk();
  api.isOpenOOXInBrowser = false;
  api.eoOdfSource = window.odfSource;
  api.OpenDocumentFromBin(null, new Uint8Array(window.workbookBytes));
  function firstColumn() {
    var col = api.wbModel.aWorksheets[0]._getColNoEmptyWithAll(0);
    return col ? { hidden: col.getHidden(), width: col.width } : null;
  }
  function a1() { return api.wbModel.aWorksheets[0].getRange2('A1').getValue(); }
`;

// A fresh vm per workbook, as a new editor session.
function openWorkbook(bytes, odfSource) {
  const context = makeContext();
  context.workbookBytes = Array.from(bytes);
  context.odfSource = odfSource;
  loadSdkjs(context);
  vm.runInContext(START_UP, context);
  return (code) => vm.runInContext(code, context);
}

const results = [];
function same(name, actual, expected) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  const ok = a === e;
  results.push(ok);
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : ` (got ${a}, expected ${e})`}`);
}

const withoutStyle = readFileSync(path.join(fixtures, 'ods-column-without-style.bin'));
const collapsed = readFileSync(path.join(fixtures, 'ods-column-collapsed.bin'));
const HIDDEN = { hidden: true, width: 0 };
// The view draws a column without a width with the default one.
const DEFAULT_WIDTH = { hidden: false, width: null };

let run = openWorkbook(withoutStyle, true);
same('from ODF, column without a style: A is visible, with the default width', run('firstColumn()'), DEFAULT_WIDTH);
same('from ODF, column without a style: A1 keeps its value', run('a1()'), '1234.5');

// What the app hands x2t on a save says nothing about the column: it is
// saved as any column of the default width.
const saved = run('api.asc_nativeGetFile()');
run = openWorkbook(Buffer.from(saved, 'latin1'), false);
same('from ODF, saved and opened again: the sheet has no column of its own for A', run('firstColumn()'), null);
same('from ODF, saved and opened again: A1 keeps its value', run('a1()'), '1234.5');

run = openWorkbook(collapsed, true);
same('from ODF, collapsed column without a style: A stays hidden', run('firstColumn()'), HIDDEN);

run = openWorkbook(withoutStyle, false);
same('not from ODF, column without a width: A stays hidden', run('firstColumn()'), HIDDEN);

const failed = results.filter((ok) => !ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
if (failed > 0) {
  console.log('Are the sdkjs patches applied? node scripts/apply-patches.mjs apply --only sdkjs');
  process.exit(1);
}
