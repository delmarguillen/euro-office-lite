// Checks the dictionary notices generator on a small dictionaries tree, and
// that the committed notices file is what the generator writes today.
//
// Run: node scripts/test-dictionary-notices.mjs
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { check, finish } from './bridge-test-harness.mjs';
import {
  NO_LICENCE_TEXT,
  NOTICES_PATH,
  generateDictionaryNotices,
  readHyphenationAliases,
  readNoticeSources,
  renderNotices,
} from './dictionary-notices.mjs';

const results = [];
const SHA = '0123456789abcdef0123456789abcdef01234567';
const NAMES = {
  aa_AA: 'Language A',
  bb_BB: 'Language B',
  cc_CC: 'Language C',
  xx_XX: 'Alias X',
};
const SHARED = 'Shared licence text.\nSecond line.';

async function writeTree(root, files) {
  for (const [relativePath, content] of Object.entries(files)) {
    const filePath = path.join(root, relativePath);
    await mkdir(path.dirname(filePath), { recursive: true });
    await writeFile(filePath, content);
  }
}

function occurrences(text, needle) {
  return text.split(needle).length - 1;
}

async function renderTree(files, aliases) {
  const root = await mkdtemp(path.join(os.tmpdir(), 'dictionary-notices-'));
  try {
    await writeTree(root, files);
    return renderNotices(await readNoticeSources(root, aliases), NAMES);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

const tree = {
  'README.md': `Copied verbatim from https://example.org/dictionaries at commit\n\`${SHA}\`.\n`,
  'manifest.json': '["aa_AA"]',
  'hyphenation.json': '["aa_AA", "bb_BB", "cc_CC"]',
  'aa_AA/aa_AA.aff': 'aff',
  'aa_AA/aa_AA.dic': 'dic',
  'aa_AA/hyph_aa_AA.dic': 'patterns',
  'aa_AA/aa_AA.json': '{"lcid": 1}',
  'aa_AA/COPYING': SHARED + '\n',
  'aa_AA/README_aa.txt': 'Only in A.',
  // The same text with Windows line endings and trailing spaces: still one text.
  'bb_BB/hyph_bb_BB.dic': 'patterns',
  'bb_BB/LICENSE.txt': SHARED.replace('\n', '  \r\n') + '\r\n',
  'cc_CC/hyph_cc_CC.dic': 'patterns',
  'cc_CC/cc_CC.json': '{}',
};
const aliases = [{ from: 'xx_XX', to: 'bb_BB' }];
const notices = await renderTree(tree, aliases);

check(results, 'a text shared by two languages is printed once',
  occurrences(notices, SHARED) === 1);
check(results, 'the later copy points to the first one',
  notices.includes('bb_BB/LICENSE.txt\n' + '-'.repeat(78) + '\n\nSame text as aa_AA/COPYING, printed in the aa_AA section above.'));
check(results, 'a text of one language only is printed in full',
  notices.includes('Only in A.'));
check(results, 'an alias is named in the section of its target',
  /bb_BB {2}Language B\n=+\n[\s\S]*?Also serves \(hyphenation only, with hyph_bb_BB\.dic\):\n {2}xx_XX {2}Alias X\n[\s\S]*?\n=+\ncc_CC/.test(notices));
check(results, 'an alias has no section of its own',
  !/^xx_XX/m.test(notices));
check(results, 'a spellcheck language lists its .aff, .dic and patterns',
  notices.includes('  dictionaries/aa_AA/aa_AA.aff\n  dictionaries/aa_AA/aa_AA.dic\n  dictionaries/aa_AA/hyph_aa_AA.dic\n'));
check(results, 'the dictionary files and the upstream .json are not printed as texts',
  !notices.includes('patterns') && !notices.includes('lcid') && !/^aa_AA\/aa_AA\.json$/m.test(notices));
check(results, 'each section states the source repository and commit',
  occurrences(notices, `Source: https://example.org/dictionaries, folder `) === 3
    && occurrences(notices, `commit ${SHA}`) === 4);
check(results, 'a language without texts says so',
  notices.includes(`cc_CC  Language C\n${'='.repeat(78)}\n\nDistributed files (inside the program):\n  dictionaries/cc_CC/hyph_cc_CC.dic\nSource: https://example.org/dictionaries, folder cc_CC, commit ${SHA}\n\nLicence: ${NO_LICENCE_TEXT}.\n`));
check(results, 'the file ends with one newline',
  notices.endsWith('.\n') && !notices.endsWith('\n\n'));

let missingName = null;
try {
  await renderTree({ ...tree, 'hyphenation.json': '["aa_AA", "bb_BB", "cc_CC", "dd_DD"]', 'dd_DD/hyph_dd_DD.dic': 'p' }, []);
} catch (error) {
  missingName = error.message;
}
check(results, 'a language without an English name fails', /no English name for dd_DD/.test(missingName ?? ''));

let notUtf8 = null;
try {
  await renderTree({ ...tree, 'cc_CC/COPYING': Buffer.from([0x63, 0xe9, 0x0a]) }, []);
} catch (error) {
  notUtf8 = error.message;
}
check(results, 'a text that is not UTF-8 fails', /cc_CC\/COPYING is not UTF-8/.test(notUtf8 ?? ''));

const rustAliases = readHyphenationAliases(
  'const HYPHENATION_ALIASES: &[(&str, &str)] = &[\n    ("de_AT", "de_DE"),\n    ("nn_NO", "nb_NO"),\n];\n',
);
check(results, 'the aliases are read from the Rust table',
  JSON.stringify(rustAliases) === JSON.stringify([{ from: 'de_AT', to: 'de_DE' }, { from: 'nn_NO', to: 'nb_NO' }]));

const rustfmtAliases = readHyphenationAliases(
  'const HYPHENATION_ALIASES: &[(&str, &str)] =\n    &[("de_AT", "de_DE"), ("nn_NO", "nb_NO")];\n',
);
check(results, 'the aliases are read from the Rust table as rustfmt writes it on two lines',
  JSON.stringify(rustfmtAliases) === JSON.stringify([{ from: 'de_AT', to: 'de_DE' }, { from: 'nn_NO', to: 'nb_NO' }]));

const committed = await readFile(NOTICES_PATH, 'utf8').catch(() => null);
check(results, 'the committed notices file is up to date (node scripts/dictionary-notices.mjs)',
  committed === await generateDictionaryNotices());
check(results, 'the committed notices file stays under 1 MB',
  committed !== null && Buffer.byteLength(committed) < 1024 * 1024);
check(results, 'ru_RU says no licence text was provided upstream',
  committed !== null && committed.includes(`ru_RU  Russian\n${'='.repeat(78)}`) && committed.includes(`Licence: ${NO_LICENCE_TEXT}.`));

finish(results);
