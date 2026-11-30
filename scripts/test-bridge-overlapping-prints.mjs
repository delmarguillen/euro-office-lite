// A print asked for while another one runs: Ctrl+P with the print dialog of
// the first still open, or held down. The backend keeps one PDF per window,
// so the second print is refused, with a notice, and writes nothing.
//
// Run: node scripts/test-bridge-overlapping-prints.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];

// A backend command the check answers when it chooses.
function deferred() {
  let resolve;
  const promise = new Promise((ok) => { resolve = ok; });
  return { promise, resolve };
}

async function settleAll() {
  for (let i = 0; i < 10; i++) await new Promise((resolve) => setImmediate(resolve));
}

// A bridge with a document open. The print dialog of each print stays open
// until the check closes it through `dialogs`.
async function makeRun() {
  const commands = [];
  const notices = [];
  const dialogs = [];
  const record = (command, answer) => () => { commands.push(command); return answer(); };
  const bridge = await loadBridge({
    invoke: {
      write_editor_bin: record('write_editor_bin', () => 'ok'),
      print_document: record('print_document', () => 'ok'),
      print_with_system_dialog: record('print_with_system_dialog', () => {
        const dialog = deferred();
        dialogs.push(dialog);
        return dialog.promise;
      }),
    },
  });
  bridge.sandbox.__TAURI__.dialog = {
    message: (text, options) => { notices.push({ text, kind: options.kind }); return Promise.resolve(); },
  };
  bridge.sandbox.AscDesktopEditor._editorWindow = {
    Asc: { editor: { asc_nativeGetFile: () => 'bin' } },
    DesktopOfflineAppDocumentEndSave() {},
  };
  bridge.sandbox.AscDesktopEditor._currentDocType = 'word';
  const print = () => { bridge.run('AscDesktopEditor.Print()'); return settleAll(); };
  const count = (command) => commands.filter((name) => name === command).length;
  return { bridge, commands, notices, dialogs, print, count };
}

const run = await makeRun();
await run.print();
check(results, 'the first print opens its dialog', run.dialogs.length === 1, run.commands.join(' '));

await run.print();
check(results, 'a second print writes no PDF over the one being printed',
  run.count('print_document') === 1 && run.count('write_editor_bin') === 1, run.commands.join(' '));
check(results, 'a second print opens no second dialog', run.dialogs.length === 1);
check(results, 'a second print is refused with a notice',
  run.notices.length === 1 && run.notices[0].kind === 'info' &&
    run.notices[0].text === run.bridge.run("_t('printBusyMsg')"),
  JSON.stringify(run.notices));

await run.print();
await run.print();
check(results, 'a held Ctrl+P gets the notice once', run.notices.length === 1, run.notices.length + ' notices');
check(results, 'a held Ctrl+P still starts no print', run.count('print_document') === 1, run.commands.join(' '));

run.dialogs[0].resolve('cancelled');
await settleAll();
check(results, 'the first print ends as it would alone',
  run.bridge.sandbox.AscDesktopEditor._isPrinting === false);

await run.print();
check(results, 'once the first print has ended, the next one prints',
  run.count('print_document') === 2 && run.dialogs.length === 2, run.commands.join(' '));
await run.print();
check(results, 'the next print gives its own notice', run.notices.length === 2, run.notices.length + ' notices');
run.dialogs[1].resolve('printed');
await settleAll();

const languages = run.bridge.run('Object.keys(_UI_STRINGS)');
const untranslated = languages.filter((language) =>
  !run.bridge.run(`_UI_STRINGS['${language}'].printBusyMsg && _UI_STRINGS['${language}'].printBusy`));
check(results, 'the notice is written in every language of the app',
  languages.length > 1 && untranslated.length === 0, 'missing: ' + untranslated.join(' '));

run.bridge.stopTimers();
finish(results);
