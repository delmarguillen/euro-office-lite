// Runs the QUnit pages of src/sdkjs/tests (the list in tests/runAll.js) in
// headless Chrome and compares the failures with a list of known ones.
//
// The pages load sdkjs from its sources: they need the develop scripts
// (src/sdkjs/develop/sdkjs/<editor>/scripts.js, from `grunt develop`). They
// take jQuery, QUnit and XRegExp from cdnjs; here those requests are answered
// from ci/sdkjs-qunit/node_modules, at the same versions, and every other
// http(s) request is refused, so the run needs no network.
//
// Unlike runAll.js, every page of the list runs, those runAll.js skips too,
// and each failure is kept by test, not by page: a new failure on a page that
// already had one still shows.
//
//   npm ci --prefix ci/sdkjs-qunit
//   (cd src/sdkjs/build && npm ci && npx grunt develop)
//   node scripts/sdkjs-qunit.mjs [--known FILE] [--baseline FILE] [--report]
//                                [--json FILE] [--pages a,b]
//
// --known: exit 1 if a test fails, or a page does not finish, that FILE does
//   not list. Without it, exit 1 on any failure.
// --baseline: the --json of a run without the patches. Each new failure then
//   says whether it also fails there (inherited) or not (ours).
// --report: never exit 1 for failures, and annotate them as warnings.
// --json: write every result there.
// --pages: run only the pages whose path contains one of these strings.
// CHROME_PATH: the Chrome to use (default: the one puppeteer installed).
// QUNIT_CONCURRENCY: pages at once (default 4). QUNIT_TIMEOUT: ms per page
// (default 180000).
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const projectRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const testsDir = path.join(projectRoot, 'src/sdkjs/tests');
const depsDir = path.join(projectRoot, 'ci/sdkjs-qunit');
const require = createRequire(path.join(depsDir, 'package.json'));

function option(name) {
  const i = process.argv.indexOf(name);
  return i === -1 ? null : process.argv[i + 1];
}

function fail(message) {
  if (process.env.GITHUB_ACTIONS) console.log(`::error::${message}`);
  console.error(`[qunit] ERROR: ${message}`);
  process.exit(1);
}

// The page list of runAll.js, read from its source so it follows the submodule.
function pageList() {
  const source = readFileSync(path.join(testsDir, 'runAll.js'), 'utf8');
  const block = source.match(/const allTests = \[([\s\S]*?)\];/);
  if (!block) fail('no allTests list in src/sdkjs/tests/runAll.js');
  const pages = [...block[1].replace(/\/\/.*$/gm, '').matchAll(/'([^']+)'/g)].map((m) => m[1]);
  const filter = option('--pages');
  if (!filter) return pages;
  const parts = filter.split(',');
  return pages.filter((page) => parts.some((part) => page.includes(part)));
}

// cdnjs path -> local file. The .min names get the files as published on npm.
const CDN = {
  '/ajax/libs/jquery/3.6.0/jquery.min.js': 'jquery/dist/jquery.min.js',
  '/ajax/libs/qunit/2.16.0/qunit.js': 'qunit/qunit/qunit.js',
  '/ajax/libs/qunit/2.16.0/qunit.min.js': 'qunit/qunit/qunit.js',
  '/ajax/libs/qunit/2.16.0/qunit.css': 'qunit/qunit/qunit.css',
  '/ajax/libs/xregexp/3.2.0/xregexp-all.min.js': 'xregexp/xregexp-all.js',
};

function cdnFile(url) {
  const { host, pathname } = new URL(url);
  if (host !== 'cdnjs.cloudflare.com' || !CDN[pathname]) return null;
  return require.resolve(CDN[pathname]);
}

const numFormatURL = pathToFileURL(path.join(testsDir, 'cell/spreadsheet-calculation/NumFormatParse.js'));

// Remove this override when the SDK uses its date helper for all four
// yearless inputs. Leave the parser and explicitly dated cases untouched.
function numFormatSource() {
  let source = readFileSync(numFormatURL, 'utf8');
  const january = "['2-Jan', 46024,";
  if (!source.includes('function getDateSerial(month, day)') || source.split(january).length !== 2) {
    fail('NumFormatParse.js changed: review the yearless date override');
  }
  source = source.replace(january, "['2-Jan', getDateSerial(1, 2),");
  for (const [input, serial, date] of [
    ['1/2', 46024, 'getDateSerial(1, 2)'],
    ['1/11', 46033, 'getDateSerial(1, 11)'],
    ['3/4', 46085, 'getDateSerial(3, 4)'],
  ]) {
    const key = `['${input}',`;
    const start = source.indexOf(key);
    const end = source.indexOf('}]', start);
    const row = source.slice(start, end);
    const expected = new RegExp(`v: ${serial}(?=\\s*})`, 'g');
    const unique = start >= 0 && start === source.lastIndexOf(key);
    if (!unique || end < 0 || row.includes("['", key.length) || row.match(expected)?.length !== 7) {
      fail(`NumFormatParse.js changed: review the date expectations for ${input}`);
    }
    source = source.slice(0, start) + row.replace(expected, `v: ${date}`) + source.slice(end);
  }
  return source;
}

async function serveOffline(page, refused) {
  await page.setRequestInterception(true);
  page.on('request', (request) => {
    const url = request.url();
    if (url === numFormatURL.href) {
      return request.respond({ status: 200, contentType: 'application/javascript', body: numFormatSource() });
    }
    if (!/^https?:/.test(url)) return request.continue();
    const file = cdnFile(url);
    if (!file) {
      refused.add(url);
      return request.abort('blockedbyclient');
    }
    const type = file.endsWith('.css') ? 'text/css' : 'application/javascript';
    return request.respond({ status: 200, contentType: type, body: readFileSync(file) });
  });
}

// One entry per test: module > name, numbered when a page repeats a name.
function testsOf(result) {
  const tests = [];
  const seen = new Map();
  for (const module of Object.values(result.modules || {})) {
    for (const test of module.tests || []) {
      const moduleName = test.module ?? module.name;
      let id = moduleName ? `${moduleName} > ${test.name}` : test.name;
      const count = (seen.get(id) || 0) + 1;
      seen.set(id, count);
      if (count > 1) id += ` #${count}`;
      let status = 'passed';
      if (test.skipped) status = 'skipped';
      else if (test.todo) status = 'todo';
      else if (test.failed > 0 || test.total === undefined) status = 'failed';
      const messages = (test.log || [])
        .filter((record) => !record.result)
        .map((record) => String(record.message ?? '').slice(0, 300));
      tests.push({ id, status, messages });
    }
  }
  return tests;
}

async function runPage(browser, runQunitWithPage, pagePath, timeout) {
  const started = Date.now();
  const page = await browser.newPage();
  const refused = new Set();
  const errors = [];
  page.on('pageerror', (error) => errors.push(String(error.message || error).slice(0, 300)));
  await serveOffline(page, refused);
  const entry = { page: pagePath, tests: [], refused: [], errors };
  try {
    const url = pathToFileURL(path.join(testsDir, pagePath)).href;
    const result = await runQunitWithPage(page, { targetUrl: url, timeout });
    entry.tests = testsOf(result);
    entry.stats = result.stats;
  } catch (error) {
    // Timeouts, crashes, and pages whose QUnit never started.
    entry.error = String(error.message || error).slice(0, 300);
  } finally {
    entry.refused = [...refused];
    entry.seconds = Math.round((Date.now() - started) / 100) / 10;
    await page.close().catch(() => {});
  }
  return entry;
}

function loadKnown(file) {
  const list = JSON.parse(readFileSync(file, 'utf8'));
  for (const item of list.known) {
    if (!item.page || !item.test || !item.reason) fail(`${file}: every entry needs page, test and reason`);
  }
  return list.known;
}

// A failure is known when an entry has its page and its test id, or "*" for
// every test of the page and for the page not finishing.
function classify(entries, known) {
  const used = new Set();
  const match = (page, id) => {
    const index = known.findIndex((k) => k.page === page && (k.test === '*' || k.test === id));
    if (index !== -1) used.add(index);
    return index !== -1;
  };
  for (const entry of entries) {
    entry.failures = [];
    if (entry.error) entry.failures.push({ id: 'page did not finish', known: match(entry.page, '*'), messages: [entry.error] });
    for (const test of entry.tests) {
      if (test.status === 'failed') entry.failures.push({ id: test.id, known: match(entry.page, test.id), messages: test.messages });
    }
  }
  const ran = new Set(entries.map((e) => e.page));
  const stale = known.filter((k, i) => !used.has(i) && ran.has(k.page));
  return stale;
}

// Failure ids of a page in a --json file, the page not finishing included.
function failuresOf(entry) {
  const ids = entry.tests.filter((t) => t.status === 'failed').map((t) => t.id);
  return entry.error ? ['page did not finish', ...ids] : ids;
}

function summaryTable(entries, baseline) {
  const head = baseline
    ? ['| Page | Tests | Failed without patches | Failed with patches | Known | New | s |', '|---|---:|---:|---:|---:|---:|---:|']
    : ['| Page | Tests | Failed | Known | New | s |', '|---|---:|---:|---:|---:|---:|'];
  const rows = [...head];
  for (const e of entries) {
    const known = e.failures.filter((f) => f.known).length;
    const fresh = e.failures.length - known;
    const failed = e.error ? `${e.failures.length - 1} + did not finish` : e.failures.length;
    const cells = [e.page, e.tests.length];
    if (baseline) {
      const before = baseline.get(e.page);
      cells.push(before ? (before.error ? `${failuresOf(before).length - 1} + did not finish` : failuresOf(before).length) : 'not run');
    }
    cells.push(failed, known, fresh ? `**${fresh}**` : 0, e.seconds);
    rows.push(`| ${cells.join(' | ')} |`);
  }
  return rows.join('\n');
}

async function main() {
  if (!existsSync(path.join(projectRoot, 'src/sdkjs/develop/sdkjs/word/scripts.js'))) {
    fail('no src/sdkjs/develop: run `npx grunt develop` in src/sdkjs/build first');
  }
  const { runQunitWithPage } = require('node-qunit-puppeteer');
  const puppeteer = require('puppeteer');
  const report = process.argv.includes('--report');
  const knownFile = option('--known');
  const known = knownFile ? loadKnown(knownFile) : [];
  const baselineFile = option('--baseline');
  const baseline = baselineFile
    ? new Map(JSON.parse(readFileSync(baselineFile, 'utf8')).entries.map((e) => [e.page, e]))
    : null;
  const pages = pageList();
  const concurrency = parseInt(process.env.QUNIT_CONCURRENCY, 10) || 4;
  const timeout = parseInt(process.env.QUNIT_TIMEOUT, 10) || 180000;

  // runQunitWithPage leaves its timeout timer armed when a page fails; the
  // late rejection belongs to a page already recorded.
  process.on('unhandledRejection', () => {});

  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_PATH || undefined,
    args: ['--no-sandbox', '--disable-setuid-sandbox', '--allow-file-access-from-files'],
  });
  console.log(`[qunit] ${await browser.version()}, ${pages.length} pages, ${concurrency} at once`);
  const started = Date.now();
  const entries = new Array(pages.length);
  let next = 0;
  async function worker() {
    while (next < pages.length) {
      const index = next++;
      entries[index] = await runPage(browser, runQunitWithPage, pages[index], timeout);
      const e = entries[index];
      const failed = e.tests.filter((t) => t.status === 'failed').length;
      console.log(`[qunit] ${e.error ? 'ERROR ' : failed ? 'FAIL  ' : 'ok    '}${e.page} (${e.tests.length} tests, ${failed} failed, ${e.seconds} s)${e.error ? `: ${e.error}` : ''}`);
    }
  }
  await Promise.all(Array.from({ length: concurrency }, worker));
  await browser.close();

  const stale = classify(entries, known);
  const fresh = entries.flatMap((e) => e.failures.filter((f) => !f.known).map((f) => ({ page: e.page, ...f })));
  const totalSeconds = Math.round((Date.now() - started) / 1000);

  const jsonFile = option('--json');
  if (jsonFile) writeFileSync(jsonFile, `${JSON.stringify({ seconds: totalSeconds, entries, stale }, null, 1)}\n`);

  const table = summaryTable(entries, baseline);
  console.log(`\n${table}\n`);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${table}\n\n`);
  for (const e of entries) {
    if (e.refused.length) console.log(`[qunit] ${e.page} asked for, and was refused: ${e.refused.join(', ')}`);
  }
  for (const k of stale) {
    const message = `known failure no longer fails: ${k.page}: ${k.test}`;
    console.log(process.env.GITHUB_ACTIONS ? `::warning::${message}` : `[qunit] ${message}`);
  }
  for (const f of fresh) {
    let origin = '';
    if (baseline) {
      const before = baseline.get(f.page);
      origin = before && failuresOf(before).includes(f.id) ? ', also without the patches: inherited' : ', only with the patches: ours';
    }
    const message = `new failure${origin}: ${f.page}: ${f.id}${f.messages.length ? ` (${f.messages[0]})` : ''}`;
    const level = report ? 'warning' : 'error';
    console.log(process.env.GITHUB_ACTIONS ? `::${level}::${message}` : `[qunit] ${message}`);
  }
  console.log(`[qunit] ${totalSeconds} s, ${fresh.length} new failures, ${stale.length} known failures that passed`);
  process.exit(fresh.length && !report ? 1 : 0);
}

main().catch((error) => fail(error.stack || String(error)));
