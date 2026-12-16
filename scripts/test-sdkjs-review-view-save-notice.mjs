// Checks the notice for a Save as or an Export asked for by hand while a
// document is shown in the Final or Original view of the review, with the
// sdkjs patches applied. The editor refuses every save there; the Save as and
// Export of src/editor-patches.js tell the user so and how to go back to the
// markup. Ctrl+S, the autosave, the markup views and a Save as after an editor
// error (which leaves the view and writes the document) show no notice.
//
// The notice itself is the one of src/bridge.js, in each of its languages: it
// names the menus of the interface as web-apps does in that language.
//
// Run: node scripts/apply-patches.mjs apply --only sdkjs
//      node scripts/test-sdkjs-review-view-save-notice.mjs [path/to/sdkjs] [path/to/web-apps]
//      node scripts/apply-patches.mjs revert --only sdkjs
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { loadBridge } from './bridge-test-harness.mjs';
import { installDesktopApp } from './sdkjs-desktop-test-harness.mjs';
import { makeReport, openWordEditor } from './sdkjs-word-test-harness.mjs';

const sdkjsRoot = process.argv[2] || undefined;
const webAppsRoot = process.argv[3] || fileURLToPath(new URL('../src/web-apps', import.meta.url));
const bridgePath = fileURLToPath(new URL('../src/bridge.js', import.meta.url));
const { same, finish } = makeReport();

const EDITOR = `
  api.DocInfo = new Asc.asc_CDocInfo();
  api.autoSaveGap = 1;
  api.autoSaveGapFast = -1;
  api.autoSaveGapSlow = -1;
  api.intervalWaitAutoSave = 0;
  function autosave() { api._autoSave(); }

  addParagraph('one two three');
  recalculate();
  function typeTracked(text) {
    doc.SetLocalTrackRevisions(true);
    doc.MoveCursorToEndPos();
    doc.EnterText(text);
    doc.SetLocalTrackRevisions(false);
  }
  function showMode(name) { api.asc_SetDisplayModeInReview(Asc.c_oAscDisplayModeInReview[name]); }
  function notices() { return reviewViewNotices; }

  // A saved document with a word the review tracks, so the views differ.
  typeTracked(' four');
  autosave();
  save();
  autosave();
`;

let run;
function openDocument() {
  run = openWordEditor(sdkjsRoot, { desktop: true });
  installDesktopApp(run, 'word');
  run(EDITOR);
}

// Save as and Export by hand in a view: refused, each with the notice.
for (const view of ['Final', 'Original']) {
  const name = `the ${view} view`;
  openDocument();
  run(`showMode('${view}');`);
  run('refusedSaveAs();');
  same(`${name}: Save as shows the notice`, run('notices()'), 1);
  run('refusedExport();');
  same(`${name}: Export shows the notice`, run('notices()'), 2);
  run('refusedSave(); autosave();');
  same(`${name}: Ctrl+S and the autosave show none`, run('notices()'), 2);
  same(`${name}: the app is asked for no file`, run('takeSaveFaults()'), []);
}

// The markup views are no views of their own: Save as and Export write.
for (const view of ['Edit', 'Simple']) {
  const name = `the ${view === 'Edit' ? 'markup' : 'simple markup'} view`;
  openDocument();
  run(`showMode('${view}');`);
  run('saveAs(); exportCopy();');
  same(`${name}: Save as and Export show no notice`, run('notices()'), 0);
  same(`${name}: the app is asked for both`, run('takeSaveFaults()'), []);
}

// After an editor error the Save as the interface advises must write: it
// leaves the view, with no notice. So does an Export.
for (const view of ['Final', 'Original']) {
  const name = `the ${view} view, an editor error`;
  openDocument();
  run(`showMode('${view}'); api.isViewMode = true; api.__eoEditingError = true;`);
  run('saveAs();');
  same(`${name}: Save as shows no notice`, run('notices()'), 0);
  same(`${name}: Save as leaves the view`, run('doc.IsViewModeInReview()'), false);
  run('exportCopy();');
  same(`${name}: Export shows no notice`, run('notices()'), 0);
  same(`${name}: the app is asked for both`, run('takeSaveFaults()'), []);
}

// The menus the notice names, as the document editor of web-apps shows them
// in each language of the bridge.
const MENU_KEYS = [
  'DE.Views.Toolbar.textTabCollaboration',
  'Common.Views.ReviewChanges.txtView',
  'Common.Views.ReviewChanges.txtMarkupCap',
  'Common.Views.ReviewChanges.txtFinalCap',
  'Common.Views.ReviewChanges.txtOriginalCap',
];
const LANGUAGES = ['en', 'es', 'fr', 'de', 'it', 'pt', 'ru', 'uk', 'zh', 'ja'];
// A word of each language for copying: the error of a view not left advises
// nothing, as the file was not changed.
const COPY_WORDS = { en: 'copy', es: 'copi', fr: 'copi', de: 'kopier', it: 'copi', pt: 'copi', ru: 'копир', uk: 'копію', zh: '复制', ja: 'コピー' };
const DICTATED = [
  ['es.reviewViewSaveMsg', 'Para usar «Guardar como» o «Exportar», salga de la vista Final u Original. Seleccione Colaboración > Modo de visualización > Revisiones y globos y vuelva a intentarlo.'],
  ['en.reviewViewNotLeftMsg', 'The document could not be saved because the editor could not exit Final or Original view. The file has not been changed.'],
  ['es.reviewViewNotLeftMsg', 'No se pudo guardar el documento porque el editor no pudo salir de la vista Final u Original. El archivo no se ha modificado.'],
];

function localeOf(lang) {
  const file = path.join(webAppsRoot, 'apps', 'documenteditor', 'main', 'locale', `${lang}.json`);
  return JSON.parse(readFileSync(file, 'utf8'));
}
function menuNames(lang) {
  const locale = localeOf(lang);
  return MENU_KEYS.map((key) => locale[key]);
}
// Save as as web-apps names it, and Export as the bridge renames Save Copy as.
function saveNames(lang) {
  return [localeOf(lang)['DE.Views.FileMenu.btnSaveAsCaption'], bridge.run(`_UI_STRINGS.${lang}.export`)];
}
// The views a Save as after an editor error could not leave.
function viewNames(lang) {
  const locale = localeOf(lang);
  return [locale['Common.Views.ReviewChanges.txtFinalCap'], locale['Common.Views.ReviewChanges.txtOriginalCap']];
}

const shown = [];
const bridge = await loadBridge({ bridgePath });
bridge.sandbox.__TAURI__.dialog = {
  message: (text, options) => { shown.push({ text, title: options.title, kind: options.kind }); return Promise.resolve(); },
};
const hasNotice = bridge.run("typeof window._eoTellSaveRefusedInReviewView === 'function'");
same('the bridge has the notice', hasNotice, true);
for (const lang of hasNotice ? LANGUAGES : []) {
  bridge.run(`window._eoCurrentLang = '${lang}';`);
  await bridge.run('window._eoTellSaveRefusedInReviewView()');
  const notice = shown.pop();
  const missing = menuNames(lang).filter((name) => !notice.text.includes(name));
  same(`${lang}: the notice names the menus of web-apps`, missing, []);
  same(`${lang}: the notice names Save as and Export`, saveNames(lang).filter((name) => !notice.text.includes(name)), []);
  same(`${lang}: the notice is in its own language`, notice.text !== bridge.run("_UI_STRINGS.en.reviewViewSaveMsg") || lang === 'en', true);
  same(`${lang}: the notice has a title and is information`, [Boolean(notice.title), notice.kind], [true, 'info']);
}
// After an editor error, a Save as that cannot leave the view: an error that
// names the view, in each language.
const hasError = bridge.run("typeof window._eoTellReviewViewNotLeft === 'function'");
same('the bridge has the error of a view not left', hasError, true);
for (const lang of hasError ? LANGUAGES : []) {
  bridge.run(`window._eoCurrentLang = '${lang}';`);
  await bridge.run('window._eoTellReviewViewNotLeft()');
  const error = shown.pop();
  same(`${lang}: the error of a view not left names the views`, viewNames(lang).filter((name) => !error.text.includes(name)), []);
  same(`${lang}: the error of a view not left is in its own language`, error.text !== bridge.run('_UI_STRINGS.en.reviewViewNotLeftMsg') || lang === 'en', true);
  same(`${lang}: the error of a view not left is a save error`, [error.title, error.kind], [bridge.run(`_UI_STRINGS.${lang}.saveError`), 'error']);
  same(`${lang}: the error of a view not left gives no advice to copy`, error.text.toLowerCase().includes(COPY_WORDS[lang]), false);
}
same('the bridge logs the Save as or Export refused',
  bridge.logs.some((line) => line.indexOf('[SAVE] Save as or Export refused after the editor error') === 0), true);
// The texts written out by hand: Spanish addresses the user as usted, and the
// error says what happened and that the file is as it was.
for (const [key, text] of DICTATED) {
  same(`${key} is the agreed text`, bridge.run(`_UI_STRINGS.${key}`), text);
}
bridge.stopTimers();

finish();
