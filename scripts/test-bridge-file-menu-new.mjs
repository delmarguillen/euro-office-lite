// Checks File > New, Ctrl+N and File > Create from template with a document
// open. web-apps sends them as execCommand('create:new', 'word'|'cell'|'slide'
// or 'template:<type>'). A blank document goes to new_blank_in_new_window and
// nothing else happens in this window; a template goes through the template
// dialog and opens in a new window. Ctrl+N is the bridge's on Linux only (on
// Windows and macOS web-apps sends create:new itself). A window started with
// a blank document begins with it. The PDF editor gets no createUrl.
//
// Run: node scripts/test-bridge-file-menu-new.mjs [path/to/bridge.js]
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { check, finish, loadBridge, projectRoot } from './bridge-test-harness.mjs';

const results = [];
const LETTER = { token: 'tok-letter', name: 'Letter.dotx' };

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function setup({ platform, docType = 'word', blank = null, spawn = 'opened', picked = LETTER } = {}) {
  const calls = [];
  const record = (command, answer) => (args) => {
    calls.push({ command, args });
    if (answer instanceof Error) throw answer;
    return answer;
  };
  // Answered late, so the check can put its fakes in place first.
  const takeBlank = () => {
    calls.push({ command: 'take_pending_blank_document', args: {} });
    return new Promise((resolve) => setTimeout(() => resolve(blank), 5));
  };
  const bridge = await loadBridge({
    platform,
    invoke: {
      take_pending_blank_document: takeBlank,
      take_pending_open_file: record('take_pending_open_file', null),
      new_blank_in_new_window: record('new_blank_in_new_window', spawn),
      new_document_in_new_window: record('new_document_in_new_window', 'opened'),
      open_in_new_window: record('open_in_new_window', 'opened'),
      pick_template: record('pick_template', picked),
      create_new: record('create_new', 'bin'),
      create_from_template: record('create_from_template', 'bin'),
      open_file: record('open_file', 'bin'),
      close_document: record('close_document', null),
      set_window_title: record('set_window_title', null),
      recovery_begin: record('recovery_begin', null),
      recovery_end: record('recovery_end', null),
    },
  });
  const env = { bridge, calls, editors: [], blanks: [], messages: [], opening: false };
  const overlay = {
    classList: {
      contains: (name) => name === 'active' && env.opening,
      add: (name) => { if (name === 'active') env.opening = true; },
      remove: (name) => { if (name === 'active') env.opening = false; },
    },
  };
  bridge.sandbox.document.getElementById = (id) => (id === 'opening' ? overlay : null);
  bridge.sandbox.__TAURI__.dialog = {
    message: (text) => { env.messages.push(text); return Promise.resolve(); },
  };
  bridge.sandbox._openEditor = (type) => { env.editors.push(type); };
  bridge.sandbox._eoNewBlankHere = (type) => { env.blanks.push(type); env.opening = true; };
  bridge.sandbox.AscDesktopEditor._currentDocType = docType;
  return env;
}

async function settle(env) {
  await sleep(30);
  env.bridge.stopTimers();
}

// The commands sent after the window started.
function sent(env) {
  return env.calls
    .filter((call) => !['take_pending_blank_document', 'take_pending_open_file'].includes(call.command))
    .map((call) => call.command)
    .join();
}

async function createNew(param, options = {}) {
  const env = await setup(options);
  await settle(env);
  env.bridge.run(`AscDesktopEditor.execCommand('create:new', ${JSON.stringify(param)})`);
  await settle(env);
  return env;
}

for (const docType of ['word', 'cell', 'slide']) {
  const env = await createNew(docType, { docType });
  const launch = env.calls.find((call) => call.command === 'new_blank_in_new_window');
  check(results, `create:new ${docType} asks for a blank ${docType} in a new window and nothing else`,
    sent(env) === 'new_blank_in_new_window' && launch.args.docType === docType
      && env.editors.length === 0 && env.blanks.length === 0 && env.messages.length === 0,
    sent(env) + ' editors=' + env.editors.join() + ' blanks=' + env.blanks.join());
  check(results, `... and this window keeps its document (${docType})`,
    env.bridge.sandbox.AscDesktopEditor._currentDocType === docType && !env.opening
      && !env.bridge.sandbox._pendingFileData);
}

for (const docType of ['word', 'cell', 'slide']) {
  const env = await createNew('template:' + docType, { docType });
  const opened = env.calls.find((call) => call.command === 'new_document_in_new_window');
  check(results, `Create from template in ${docType} asks for a template and starts it in a new window`,
    sent(env) === 'pick_template,new_document_in_new_window' && opened.args.token === LETTER.token
      && env.editors.length === 0,
    sent(env));
}

{
  const env = await createNew('template:word', { picked: null });
  check(results, 'cancelling the template dialog starts nothing', sent(env) === 'pick_template', sent(env));
}

for (const param of ['visio', 'form', 'pdf', 'template:form', 'template:visio', '', null, 'word ']) {
  const env = await createNew(param);
  check(results, `create:new ${JSON.stringify(param)} does nothing`,
    sent(env) === '' && env.editors.length === 0 && env.blanks.length === 0, sent(env));
}

for (const param of ['word', 'template:word']) {
  const env = await setup();
  await settle(env);
  env.opening = true;
  env.bridge.run(`AscDesktopEditor.execCommand('create:new', ${JSON.stringify(param)})`);
  await settle(env);
  check(results, `create:new ${param} during an open in progress does nothing`, sent(env) === '', sent(env));
}

{
  const env = await setup();
  await settle(env);
  env.bridge.run(`AscDesktopEditor.execCommand('create:new', 'word')`);
  env.bridge.run(`AscDesktopEditor.execCommand('create:new', 'word')`);
  await settle(env);
  check(results, 'two in a row open two windows', sent(env) === 'new_blank_in_new_window,new_blank_in_new_window', sent(env));
}

{
  const env = await createNew('word', { spawn: new Error('spawn: denied') });
  check(results, 'a launch that fails says so and leaves this window as it is',
    env.messages.length === 1 && /new window/.test(env.messages[0])
      && env.bridge.sandbox.AscDesktopEditor._currentDocType === 'word' && env.editors.length === 0,
    env.messages.join());
}

// Ctrl+N.
function keydown(env, init) {
  const event = {
    key: 'n', ctrlKey: false, shiftKey: false, altKey: false, metaKey: false,
    prevented: false, stopped: false,
    preventDefault() { this.prevented = true; },
    stopPropagation() { this.stopped = true; },
    ...init,
  };
  env.bridge.sandbox.__key = event;
  // 'missing' on a bridge without it, so the remaining checks still run.
  const taken = env.bridge.run(
    "typeof _eoNewDocumentShortcut === 'function' ? _eoNewDocumentShortcut(__key) : 'missing'");
  return { taken, event };
}

for (const docType of ['word', 'cell', 'slide']) {
  const env = await setup({ docType });
  await settle(env);
  const { taken, event } = keydown(env, { ctrlKey: true });
  await settle(env);
  const launch = env.calls.find((call) => call.command === 'new_blank_in_new_window');
  check(results, `Ctrl+N in ${docType} on Linux asks for a blank ${docType} in a new window`,
    taken === true && event.prevented && sent(env) === 'new_blank_in_new_window' && launch.args.docType === docType,
    sent(env));
}

{
  const env = await setup();
  await settle(env);
  const { taken } = keydown(env, { ctrlKey: true, key: 'N' });
  await settle(env);
  check(results, '... also with Caps Lock on', taken === true && sent(env) === 'new_blank_in_new_window', sent(env));
}

for (const [label, init] of [
  ['Ctrl+Shift+N', { ctrlKey: true, shiftKey: true, key: 'N' }],
  ['Ctrl+Alt+N', { ctrlKey: true, altKey: true }],
  ['Super+N', { metaKey: true }],
  ['N alone', {}],
  ['Ctrl+M', { ctrlKey: true, key: 'm' }],
]) {
  const env = await setup();
  await settle(env);
  const { taken, event } = keydown(env, init);
  await settle(env);
  check(results, `${label} is left alone`, taken === false && !event.prevented && sent(env) === '', sent(env));
}

for (const platform of ['Win32', 'MacIntel']) {
  const env = await setup({ platform });
  await settle(env);
  const { taken, event } = keydown(env, platform === 'MacIntel' ? { metaKey: true } : { ctrlKey: true });
  await settle(env);
  check(results, `on ${platform} the bridge leaves Ctrl+N to web-apps`,
    taken === false && !event.prevented && sent(env) === '', sent(env));
}

for (const docType of ['pdf', null]) {
  const env = await setup({ docType });
  await settle(env);
  const { taken } = keydown(env, { ctrlKey: true });
  await settle(env);
  check(results, `Ctrl+N with ${docType || 'no document'} does nothing`, taken === false && sent(env) === '', sent(env));
}

{
  const env = await setup();
  await settle(env);
  env.opening = true;
  const { taken } = keydown(env, { ctrlKey: true });
  await settle(env);
  check(results, 'Ctrl+N during an open in progress does nothing', taken === true && sent(env) === '', sent(env));
}

// A window started with a blank document.
for (const docType of ['word', 'cell', 'slide']) {
  const env = await setup({ docType: null, blank: docType });
  await settle(env);
  const order = env.calls.map((call) => call.command);
  check(results, `a window started with a blank ${docType} begins with it, before taking any file`,
    env.blanks.join() === docType && sent(env) === ''
      && order.indexOf('take_pending_blank_document') === 0
      && order.indexOf('take_pending_open_file') > 0,
    order.join() + ' blanks=' + env.blanks.join());
}

{
  const env = await setup({ docType: null });
  await settle(env);
  check(results, 'a window started without one stays on the start screen',
    env.blanks.length === 0 && env.editors.length === 0 && sent(env) === '', sent(env));
}

{
  const env = await setup({ docType: null, blank: 'word' });
  env.opening = true;
  await settle(env);
  check(results, 'a blank document whose window is already opening something goes to another window',
    env.blanks.length === 0 && sent(env) === 'new_blank_in_new_window', sent(env));
}

{
  const env = await setup({ docType: null, blank: 'pdf' });
  await settle(env);
  check(results, 'an unknown blank type starts nothing', env.blanks.length === 0 && sent(env) === '', sent(env));
}

// editor-patches.js: createUrl for the three editors and not for the PDF one.
{
  const source = fs.readFileSync(path.join(projectRoot, 'src/editor-patches.js'), 'utf8').replace(/\r\n/g, '\n');
  const helper = source.match(/function _createUrlFor\(docType\) \{[\s\S]*?\n    \}/);
  check(results, 'editor-patches.js has _createUrlFor', helper !== null);
  if (helper) {
    const createUrlFor = vm.runInNewContext(`(${helper[0]})`);
    check(results, '... desktop://create.new for word, cell and slide',
      ['word', 'cell', 'slide'].every((type) => createUrlFor(type) === 'desktop://create.new'));
    check(results, '... and none for pdf or anything else',
      [createUrlFor('pdf'), createUrlFor('visio'), createUrlFor(undefined)].every((url) => url === undefined));
  }
  check(results, '... and the editor config uses it',
    /editorConfig: \{[\s\S]{0,200}createUrl: _createUrlFor\(docType\),/.test(source));
  check(results, 'both keydown handlers pass Ctrl+N to the bridge',
    (source.match(/window\._eoNewDocumentShortcut\(e\);/g) || []).length === 2);
  check(results, 'the start screen buttons and a new window share newBlankHere',
    /window\._eoNewBlankHere = newBlankHere;/.test(source)
      && /btn\.addEventListener\('click', function\(\) \{\s*newBlankHere\(btn\.dataset\.type\);/.test(source));
}

finish(results);
