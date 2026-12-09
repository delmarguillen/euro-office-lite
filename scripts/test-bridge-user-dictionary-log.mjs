// Checks what the bridge logs about the folders of the user's dictionary
// folder: one that only carries hyphenation patterns is said to be used for
// that, and is not listed among the ignored ones.
//
// Run: node scripts/test-bridge-user-dictionary-log.mjs [path/to/bridge.js]
import { check, finish, loadBridge } from './bridge-test-harness.mjs';

const results = [];

// What the bridge logs about the folders when the backend answers `answer`.
async function logFor(answer) {
  const bridge = await loadBridge({ invoke: { list_user_dictionaries: () => answer } });
  await new Promise((resolve) => setImmediate(resolve));
  bridge.stopTimers();
  return bridge.logs.filter((line) => line.includes('user dictionar'));
}

const mixed = await logFor({ valid: ['uk_UA'], skipped: ['half'], hyphenation_only: ['xx_YY'] });
check(results, 'a folder with only patterns is logged as used for hyphenation',
  mixed.some((line) => line.includes('used only for hyphenation: xx_YY')), JSON.stringify(mixed));
check(results, 'it is not among the ignored folders',
  mixed.some((line) => line.includes('ignored') && line.includes('half') && !line.includes('xx_YY')),
  JSON.stringify(mixed));

const only = await logFor({ valid: [], skipped: [], hyphenation_only: ['xx_YY'] });
check(results, 'with no other skipped folder nothing is logged as ignored',
  !only.some((line) => line.includes('ignored')), JSON.stringify(only));

const older = await logFor({ valid: [], skipped: ['half'] });
check(results, 'an answer without the list still logs the ignored folders',
  older.some((line) => line.includes('ignored') && line.includes('half'))
  && !older.some((line) => line.includes('hyphenation')), JSON.stringify(older));

finish(results);
