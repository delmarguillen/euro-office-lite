// Checks the start screen once Recover has been pressed for a document that
// opens in an editor: the page loads again to mount that editor and shows no
// opening indicator meanwhile, so nothing else must start opening here, or the
// backend's open document could end up being another file than the recovered
// one the editor shows. Files still in the backend's queue stay there for the
// page loaded again, which takes them when it loads; a file already in hand
// goes to a new window. The Recover handler is the real one, cut from
// editor-patches.js.
//
// Run: node scripts/test-bridge-leaving-for-recover.mjs [path/to/bridge.js]
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { check, finish, loadBridge, projectRoot } from './bridge-test-harness.mjs';

const results = [];
const REPORT = { token: 'tok-report', name: 'b.docx' };
const CRASHED = { id: 'rec-1', docType: 'word' };
const CRASHED_NOTES = { id: 'rec-2', docType: 'markdown' };
const RECOVER_KEY = 'eo-pending-recover-id';

const START = '    function _recoverDocument(candidate) {';
const END = '\n    }\n';

// The start screen's Recover handler, cut from editor-patches.js.
async function recoverSource() {
  const raw = await readFile(path.join(projectRoot, 'src', 'editor-patches.js'), 'utf8');
  const source = raw.replace(/\r\n/g, '\n');
  const start = source.indexOf(START);
  const end = source.indexOf(END, start);
  if (start < 0 || end < 0) throw new Error('editor-patches.js: cannot find _recoverDocument');
  return source.slice(start, end + END.length);
}

function fakeOpeningOverlay() {
  const classes = new Set();
  return {
    classList: {
      add: (name) => classes.add(name),
      remove: (name) => classes.delete(name),
      contains: (name) => classes.has(name),
    },
  };
}

async function setup() {
  const env = { queue: [], sameWindow: [], newWindow: [], reloads: 0 };
  const bridge = await loadBridge({
    invoke: {
      take_pending_open_file: () => env.queue.shift() || null,
      open_in_new_window: (args) => { env.newWindow.push(args.token); return 'opened'; },
    },
  });
  env.bridge = bridge;
  env.overlay = fakeOpeningOverlay();
  bridge.sandbox.document.getElementById = (id) => (id === 'opening' ? env.overlay : null);
  bridge.sandbox.location = { href: 'index.html', reload: () => { env.reloads += 1; } };
  // editor-patches.js, _openPath: the file opens here behind the indicator.
  bridge.sandbox._eoOpenPath = (file) => {
    env.sameWindow.push(file.token);
    env.overlay.classList.add('active');
    return Promise.resolve(true);
  };
  bridge.sandbox.AscDesktopEditor._currentDocType = null;
  bridge.run(await recoverSource());
  env.recover = (candidate) => bridge.run(`_recoverDocument(${JSON.stringify(candidate)})`);
  env.recoverId = () => bridge.sandbox.localStorage.getItem(RECOVER_KEY);
  env.markdownPage = () => String(bridge.sandbox.location.href).startsWith('markdown/markdown.html');
  return env;
}

function handOver(env, ...files) {
  env.queue.push(...files);
  env.bridge.emit('pending-open-file');
}

const settle = (env) => new Promise((resolve) => setTimeout(resolve, 20))
  .then(() => env.bridge.stopTimers());

const state = (env) =>
  `reloads=${env.reloads} recoverId=${env.recoverId()} sameWindow=${env.sameWindow} newWindow=${env.newWindow} queue=${env.queue.map((file) => file.token)}`;

{
  const env = await setup();
  env.recover(CRASHED);
  await settle(env);
  check(results, 'Recover loads the page again with the id of the document to recover',
    env.reloads === 1 && env.recoverId() === CRASHED.id && !env.markdownPage(), state(env));
}

{
  const env = await setup();
  env.recover(CRASHED);
  handOver(env, REPORT);
  await settle(env);
  check(results, 'after Recover, a file from the Finder does not start opening here',
    env.reloads === 1 && env.sameWindow.length === 0, state(env));
  check(results, '... and stays in the queue for the page loaded again',
    env.queue.length === 1 && env.queue[0].token === REPORT.token && env.newWindow.length === 0, state(env));
}

{
  const env = await setup();
  env.recover(CRASHED);
  await env.bridge.run(`AscDesktopEditor.LocalFileOpen(${JSON.stringify(REPORT)})`);
  await settle(env);
  check(results, 'after Recover, a file in hand opens in a new window',
    env.sameWindow.length === 0 && env.newWindow.join() === REPORT.token, state(env));
}

{
  const env = await setup();
  env.recover(CRASHED_NOTES);
  await settle(env);
  check(results, 'Recover of a Markdown document goes to the Markdown page without loading this one again',
    env.markdownPage() && env.reloads === 0 && env.recoverId() === null, state(env));
}

{
  const env = await setup();
  handOver(env, REPORT);
  await settle(env);
  check(results, 'without Recover, a file from the Finder still opens here',
    env.sameWindow.join() === REPORT.token && env.newWindow.length === 0, state(env));
}

finish(results);
