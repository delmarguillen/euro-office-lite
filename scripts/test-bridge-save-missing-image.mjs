// Checks the dialog a save shows when the backend refuses it because an image
// of the document is gone from the instance folder: Save, Save As and the PDF
// export say so, in every language of the app, and any other failure keeps
// the generic save error.
//
// Run: node scripts/test-bridge-save-missing-image.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];
const MISSING = 'save-missing-image: image1.png is no longer in /home/ana/.cache/org.euro-office.lite/tmp/instances/1-2/media';
const OTHER = 'x2t did not write the whole document: the PDF has no end mark';

async function setup(failure, target) {
  const fail = () => { throw failure; };
  const bridge = await loadBridge({
    invoke: {
      write_editor_bin: () => 'ok',
      current_document: () => ({ token: 'tok-current', name: 'report.docx' }),
      save_file: fail,
      save_file_as: fail,
      pick_save_target: () => ({ token: 'tok-copy', name: target }),
      recovery_mark_saved: () => null,
    },
  });
  const messages = [];
  const endSaves = [];
  bridge.sandbox.__TAURI__.dialog = {
    message: (text, options) => { messages.push({ text, title: options && options.title }); return Promise.resolve(); },
  };
  bridge.sandbox.AscDesktopEditor._currentDocType = 'word';
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave: (code) => endSaves.push(code),
  };
  return { bridge, messages, endSaves, t: (key) => bridge.run(`_t(${JSON.stringify(key)})`) };
}

async function save(param, failure, target = 'copy.docx') {
  const env = await setup(failure, target);
  await env.bridge.run(`AscDesktopEditor.LocalFileSave(${JSON.stringify(param)}, '', null, 65, '{}')`);
  env.bridge.stopTimers();
  return env;
}

function showsOnly(env, key) {
  return env.messages.length === 1 && env.messages[0].text === env.t(key)
    && env.messages[0].title === env.t('saveError');
}

const ways = [['Save', '', 'copy.docx'], ['Save As', 'saveas=true;', 'copy.docx'], ['The PDF export', 'saveas=true;', 'copy.pdf']];
for (const [name, param, target] of ways) {
  let env = await save(param, MISSING, target);
  check(results, `${name} refused for a missing image says so`, showsOnly(env, 'saveMissingImageMsg'),
    JSON.stringify(env.messages));
  check(results, '... and ends the save as failed', env.endSaves.join() === '1', env.endSaves.join());

  env = await save(param, new Error(MISSING), target);
  check(results, `${name} refused the same way, thrown as an Error, says so too`,
    showsOnly(env, 'saveMissingImageMsg'), JSON.stringify(env.messages));

  env = await save(param, OTHER, target);
  check(results, `${name} failing for another reason keeps the generic message`,
    showsOnly(env, 'saveErrorMsg'), JSON.stringify(env.messages));
}

const env = await setup(OTHER, 'copy.docx');
const languages = env.bridge.run('Object.keys(_UI_STRINGS)');
const english = env.bridge.run('_UI_STRINGS.en.saveMissingImageMsg');
check(results, 'the app has its texts in ten languages', languages.length === 10, languages.join());
check(results, 'the message is there in English', typeof english === 'string' && english.length > 0, english);
check(results, '... and is not the generic one', english !== env.t('saveErrorMsg'), english);
for (const code of languages) {
  const own = env.bridge.run(`(_UI_STRINGS[${JSON.stringify(code)}] || {}).saveMissingImageMsg`);
  const lead = env.bridge.run(`(_UI_STRINGS[${JSON.stringify(code)}] || {}).saveElsewhereMsg`);
  const written = typeof own === 'string' && own.length > 0 && (code === 'en' || own !== english);
  check(results, `the message is written in ${code}`, written, own);
  // Every save error opens with the same sentence in its language.
  const opening = typeof lead === 'string' ? lead.split('\n\n')[0] : null;
  check(results, `... and opens like the other save errors in ${code}`,
    written && own.split('\n\n')[0] === opening, opening);
}
env.bridge.stopTimers();

finish(results);
