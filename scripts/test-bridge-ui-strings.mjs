// Checks the interface translations: every language has every key of `en`, no
// language has a key `en` lacks, each text is a non-empty string, and each text
// keeps the {placeholders} and the \n line breaks of the English one.
//
// Run: node scripts/test-bridge-ui-strings.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];
const bridge = await loadBridge({});
const strings = JSON.parse(bridge.run('JSON.stringify(_UI_STRINGS)'));
const en = strings.en;
const markers = (text) => JSON.stringify((text.match(/\{\w+\}|%s|\n/g) || []).sort());

check(results, 'English is there and has texts', en && Object.keys(en).length > 0);
for (const [lang, table] of Object.entries(strings)) {
  if (lang === 'en') continue;
  const missing = Object.keys(en).filter((key) => !(key in table));
  const extra = Object.keys(table).filter((key) => !(key in en));
  const empty = Object.keys(table).filter((key) => typeof table[key] !== 'string' || table[key].trim() === '');
  const changed = Object.keys(table).filter((key) => key in en && typeof table[key] === 'string' && markers(table[key]) !== markers(en[key]));
  check(results, `${lang} has every key of en`, missing.length === 0, missing.join());
  check(results, `${lang} has no key that en lacks`, extra.length === 0, extra.join());
  check(results, `${lang} has no empty text`, empty.length === 0, empty.join());
  check(results, `${lang} keeps the placeholders and line breaks of en`, changed.length === 0, changed.join());
}

bridge.stopTimers();
finish(results);
