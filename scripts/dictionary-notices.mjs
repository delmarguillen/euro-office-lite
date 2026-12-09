// Generates the third-party notices file of the bundled dictionaries from the
// licence and README texts kept in src/dictionaries/<lang>/. The installers
// ship that file next to the program; the texts themselves are not copied to
// the frontend, so they are not embedded in the executable.
//
// Run: node scripts/dictionary-notices.mjs          rewrite the committed file
//      node scripts/dictionary-notices.mjs --check  fail if it is out of date
import { existsSync } from 'node:fs';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  listedLanguages,
  servedDictionaryFiles,
  upstreamMetadataFile,
} from './dictionary-files.mjs';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const projectRoot = path.resolve(scriptDir, '..');

export const DICTIONARIES_DIR = path.join(projectRoot, 'src', 'dictionaries');
export const ALIASES_SOURCE = path.join(projectRoot, 'src-tauri', 'src', 'dictionaries.rs');
// Inside src-tauri so that one relative path declares it as a resource on every
// platform: a path above src-tauri would be installed under _up_/.
export const NOTICES_PATH = path.join(projectRoot, 'src-tauri', 'licenses', 'dictionaries.txt');

export const NO_LICENCE_TEXT = 'no licence text provided upstream';

const RULE = '='.repeat(78);
const THIN_RULE = '-'.repeat(78);

// English names, fixed here so the output does not depend on the ICU data of
// the Node that runs the script.
export const LANGUAGE_NAMES = {
  bg_BG: 'Bulgarian',
  ca_ES: 'Catalan',
  cs_CZ: 'Czech',
  da_DK: 'Danish',
  de_AT: 'German (Austria)',
  de_CH: 'German (Switzerland)',
  de_DE: 'German (Germany)',
  el_GR: 'Greek',
  en_AU: 'English (Australia)',
  en_GB: 'English (United Kingdom)',
  en_US: 'English (United States)',
  es_ES: 'Spanish (Spain)',
  fr_FR: 'French (France)',
  gl_ES: 'Galician',
  hr_HR: 'Croatian',
  hu_HU: 'Hungarian',
  id_ID: 'Indonesian',
  it_IT: 'Italian',
  lv_LV: 'Latvian',
  mn_MN: 'Mongolian',
  nb_NO: 'Norwegian Bokmål',
  nl_NL: 'Dutch',
  nn_NO: 'Norwegian Nynorsk',
  pl_PL: 'Polish',
  pt_BR: 'Portuguese (Brazil)',
  pt_PT: 'Portuguese (Portugal)',
  ro_RO: 'Romanian',
  ru_RU: 'Russian',
  sk_SK: 'Slovak',
  sl_SI: 'Slovenian',
  sr_Cyrl_RS: 'Serbian (Cyrillic)',
  sr_Latn_RS: 'Serbian (Latin)',
  sv_SE: 'Swedish',
  uk_UA: 'Ukrainian',
};

function languageName(language, names) {
  const name = names[language];
  if (name) return name;
  throw new Error(`no English name for ${language}; add it to LANGUAGE_NAMES in scripts/dictionary-notices.mjs`);
}

async function readFolderList(dictionariesDir, fileName) {
  const list = JSON.parse(await readFile(path.join(dictionariesDir, fileName), 'utf8'));
  if (Array.isArray(list) && list.every((entry) => typeof entry === 'string')) return list;
  throw new Error(`src/dictionaries/${fileName} must be an array of language folder names`);
}

// The README states the upstream repository and commit in one sentence:
// "Copied verbatim from <url> at commit `<sha>`."
export function readProvenance(readme) {
  const match = /Copied verbatim from (\S+) at commit\s+`([0-9a-f]{40})`/.exec(readme);
  if (!match) throw new Error('src/dictionaries/README.md does not state "Copied verbatim from <url> at commit `<sha>`"');
  return { repository: match[1], commit: match[2] };
}

// The aliases are the Rust handler's table; reading it keeps the notices in
// step with what the app actually serves under another name.
export function readHyphenationAliases(rustSource) {
  const table = /const HYPHENATION_ALIASES: &\[\(&str, &str\)\] =\s*&\[([\s\S]*?)\];/.exec(rustSource);
  if (!table) throw new Error('HYPHENATION_ALIASES not found in src-tauri/src/dictionaries.rs');
  const pairs = [...table[1].matchAll(/\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*\)/g)];
  return pairs.map(([, from, to]) => ({ from, to }));
}

// Line endings and trailing spaces vary between copies of the same licence;
// they are the only difference normalised away.
export function normaliseText(raw) {
  return raw
    .replace(/^﻿/, '')
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]+$/gm, '')
    .replace(/^\n+/, '')
    .replace(/\n+$/, '');
}

function decodeUtf8(buffer, relativePath) {
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(buffer);
  } catch {
    throw new Error(`${relativePath} is not UTF-8 text; a notice text must be`);
  }
}

async function readNoticeTexts(dictionariesDir, language, served) {
  const skipped = new Set([...served, upstreamMetadataFile(language)]);
  const entries = await readdir(path.join(dictionariesDir, language), { withFileTypes: true });
  const fileNames = entries
    .filter((entry) => entry.isFile() && !skipped.has(entry.name))
    .map((entry) => entry.name)
    .sort();
  const texts = [];
  for (const fileName of fileNames) {
    const relativePath = `${language}/${fileName}`;
    const buffer = await readFile(path.join(dictionariesDir, language, fileName));
    texts.push({ path: relativePath, text: normaliseText(decodeUtf8(buffer, relativePath)) });
  }
  return texts;
}

// Everything the notices are made of, read from a dictionaries directory laid
// out like src/dictionaries.
export async function readNoticeSources(dictionariesDir, aliases) {
  const spellcheck = await readFolderList(dictionariesDir, 'manifest.json');
  const hyphenation = await readFolderList(dictionariesDir, 'hyphenation.json');
  const provenance = readProvenance(await readFile(path.join(dictionariesDir, 'README.md'), 'utf8'));
  const languages = [];
  for (const code of listedLanguages(spellcheck, hyphenation)) {
    const served = servedDictionaryFiles(code, spellcheck, hyphenation);
    languages.push({
      code,
      served,
      aliases: aliases.filter((alias) => alias.to === code).map((alias) => alias.from),
      texts: await readNoticeTexts(dictionariesDir, code, served),
    });
  }
  return { provenance, languages };
}

function aliasLines(language, names) {
  if (language.aliases.length === 0) return [];
  const hyphenationFile = `hyph_${language.code}.dic`;
  return [
    `Also serves (hyphenation only, with ${hyphenationFile}):`,
    ...language.aliases.map((alias) => `  ${alias}  ${languageName(alias, names)}`),
  ];
}

function sectionHeader(language, provenance, names) {
  return [
    RULE,
    `${language.code}  ${languageName(language.code, names)}`,
    RULE,
    '',
    'Distributed files (inside the program):',
    ...language.served.map((file) => `  dictionaries/${language.code}/${file}`),
    ...aliasLines(language, names),
    `Source: ${provenance.repository}, folder ${language.code}, commit ${provenance.commit}`,
    '',
  ];
}

function sectionOf(relativePath) {
  return relativePath.split('/')[0];
}

function reference(entry, firstPath) {
  if (sectionOf(firstPath) === sectionOf(entry.path)) return `Same text as ${firstPath}, printed above.`;
  return `Same text as ${firstPath}, printed in the ${sectionOf(firstPath)} section above.`;
}

function textBlock(entry, firstPathOf) {
  const firstPath = firstPathOf.get(entry.text);
  const body = firstPath === entry.path ? entry.text : reference(entry, firstPath);
  return [THIN_RULE, entry.path, THIN_RULE, '', body, ''];
}

function languageSection(language, provenance, firstPathOf, names) {
  const lines = sectionHeader(language, provenance, names);
  if (language.texts.length === 0) return [...lines, `Licence: ${NO_LICENCE_TEXT}.`, ''];
  return [...lines, ...language.texts.flatMap((entry) => textBlock(entry, firstPathOf))];
}

// The first path that carries each distinct text, in output order: that is
// where the text is printed, and every later copy points to it.
function firstPaths(languages) {
  const firstPathOf = new Map();
  for (const entry of languages.flatMap((language) => language.texts)) {
    if (!firstPathOf.has(entry.text)) firstPathOf.set(entry.text, entry.path);
  }
  return firstPathOf;
}

function preamble({ provenance, languages }, names) {
  return [
    'THIRD-PARTY NOTICES: SPELLCHECK AND HYPHENATION DICTIONARIES',
    '',
    'Euro-Office Lite includes the spellcheck and hyphenation dictionaries listed',
    `below, unmodified, from ${provenance.repository}`,
    `at commit ${provenance.commit}.`,
    '',
    'Each section names the language, the dictionary files distributed and where',
    'they come from, followed by the licence and README texts that came with them.',
    'A text that came with several languages is printed once, in the first section',
    'that carries it; the later ones point to it.',
    '',
    'Languages:',
    ...languages.map((language) => `  ${language.code}  ${languageName(language.code, names)}`),
    '',
  ];
}

export function renderNotices(sources, names = LANGUAGE_NAMES) {
  const firstPathOf = firstPaths(sources.languages);
  const sections = sources.languages.flatMap((language) =>
    languageSection(language, sources.provenance, firstPathOf, names),
  );
  return [...preamble(sources, names), ...sections].join('\n');
}

export async function generateDictionaryNotices(
  dictionariesDir = DICTIONARIES_DIR,
  aliasesSource = ALIASES_SOURCE,
) {
  const aliases = readHyphenationAliases(await readFile(aliasesSource, 'utf8'));
  return renderNotices(await readNoticeSources(dictionariesDir, aliases));
}

async function main() {
  const notices = await generateDictionaryNotices();
  const relativePath = path.relative(projectRoot, NOTICES_PATH);
  if (!process.argv.includes('--check')) {
    await mkdir(path.dirname(NOTICES_PATH), { recursive: true });
    await writeFile(NOTICES_PATH, notices);
    console.log(`[dictionary-notices] wrote ${relativePath} (${Buffer.byteLength(notices)} bytes)`);
    return;
  }
  const committed = existsSync(NOTICES_PATH) ? await readFile(NOTICES_PATH, 'utf8') : null;
  if (committed === notices) return;
  console.error(`[dictionary-notices] ${relativePath} is out of date; run node scripts/dictionary-notices.mjs`);
  process.exitCode = 1;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
