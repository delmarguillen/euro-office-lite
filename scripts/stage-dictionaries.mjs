// Stages the dictionaries the app serves into a frontend directory: the two
// folder lists, and the spellcheck and hyphenation files they name, nothing else.
// The release build (scripts/build-frontend-prod.mjs) and the development build
// (scripts/prepare-dist.sh) both use it, so both ship the same dictionary files.
//
// Run: node scripts/stage-dictionaries.mjs <target dir>
import { existsSync } from 'node:fs';
import { copyFile, mkdir, readdir, readFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  DICTIONARY_LISTS,
  listedLanguages,
  servedDictionaryFiles,
} from './dictionary-files.mjs';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const defaultProjectRoot = path.resolve(scriptDir, '..');

function fail(message) {
  console.error(`[frontend-prod] ERROR: ${message}`);
  process.exit(1);
}

function requirePath(filePath, hint) {
  if (!existsSync(filePath)) {
    fail(`${filePath} is missing${hint ? `; ${hint}` : ''}`);
  }
}

async function copyRequired(source, destination) {
  requirePath(source);
  await mkdir(path.dirname(destination), { recursive: true });
  await copyFile(source, destination);
}

// The dictionaries are committed, not fetched: the build only has to copy them
// to the root of the served frontend, where the spellcheck worker looks for
// dictionaries/<lang>/<lang>.aff and sdkjs for dictionaries/<lang>/hyph_<lang>.dic.
// Two lists name the folders, because the two features need different files and
// only one of them is offered by the shell:
//   manifest.json     spellcheck; the bridge offers exactly these to the editor.
//   hyphenation.json  hyphenation; read only here, sdkjs asks for it by name.
// A folder may be in both. A list that disagrees with what is on disk would ship
// either a language that cannot be served or a folder nobody can reach, so both
// directions fail the build here instead.
async function readFolderList(sourceDir, fileName, purpose) {
  const listPath = path.join(sourceDir, fileName);
  requirePath(listPath, `the ${purpose} dictionary list is required`);

  let list;
  try {
    list = JSON.parse(await readFile(listPath, 'utf8'));
  } catch (error) {
    fail(`src/dictionaries/${fileName} is not valid JSON: ${error.message}`);
  }
  if (!Array.isArray(list) || list.some((entry) => typeof entry !== 'string')) {
    fail(`src/dictionaries/${fileName} must be an array of language folder names`);
  }
  return list;
}

function requireListedFoldersExist(list, fileName, onDisk) {
  const missing = list.filter((language) => !onDisk.includes(language));
  if (missing.length === 0) return;
  fail(
    `src/dictionaries/${fileName} lists ${missing.join(', ')}, but ` +
      `src/dictionaries/ has no such folder (present: ${onDisk.join(', ') || 'none'})`,
  );
}

function requireEveryFolderListed(onDisk, spellcheck, hyphenation) {
  const unlisted = onDisk.filter(
    (language) => !spellcheck.includes(language) && !hyphenation.includes(language),
  );
  if (unlisted.length === 0) return;
  fail(
    `src/dictionaries/ contains ${unlisted.join(', ')}, which neither manifest.json ` +
      'nor hyphenation.json lists; add the folder name to a list or remove the folder',
  );
}

function requireFolderFiles(sourceDir, languages, fileNamesFor, purpose) {
  for (const language of languages) {
    for (const fileName of fileNamesFor(language)) {
      requirePath(
        path.join(sourceDir, language, fileName),
        `the ${language} ${purpose} folder must contain ${fileName}`,
      );
    }
  }
}

// Only what the app serves goes to the frontend, which Tauri embeds in the
// executable. The licence and README texts beside each dictionary reach the user
// through the installed notices file (scripts/dictionary-notices.mjs) instead.
async function copyServedDictionaryFiles(sourceDir, targetDir, spellcheck, hyphenation) {
  for (const fileName of DICTIONARY_LISTS) {
    await copyRequired(path.join(sourceDir, fileName), path.join(targetDir, fileName));
  }
  for (const language of listedLanguages(spellcheck, hyphenation)) {
    for (const fileName of servedDictionaryFiles(language, spellcheck, hyphenation)) {
      await copyRequired(path.join(sourceDir, language, fileName), path.join(targetDir, language, fileName));
    }
  }
}

export async function stageDictionaries(projectRoot, targetDir) {
  const sourceDir = path.join(projectRoot, 'src', 'dictionaries');
  const spellcheck = await readFolderList(sourceDir, 'manifest.json', 'spellcheck');
  const hyphenation = await readFolderList(sourceDir, 'hyphenation.json', 'hyphenation');

  const entries = await readdir(sourceDir, { withFileTypes: true });
  const onDisk = entries.filter((entry) => entry.isDirectory()).map((entry) => entry.name);

  requireListedFoldersExist(spellcheck, 'manifest.json', onDisk);
  requireListedFoldersExist(hyphenation, 'hyphenation.json', onDisk);
  requireEveryFolderListed(onDisk, spellcheck, hyphenation);
  requireFolderFiles(
    sourceDir,
    spellcheck,
    (language) => [`${language}.aff`, `${language}.dic`],
    'spellcheck',
  );
  requireFolderFiles(
    sourceDir,
    hyphenation,
    (language) => [`hyph_${language}.dic`],
    'hyphenation',
  );

  await copyServedDictionaryFiles(sourceDir, targetDir, spellcheck, hyphenation);
  console.log(`[frontend-prod] spellcheck dictionaries staged: ${spellcheck.join(', ')}`);
  console.log(`[frontend-prod] hyphenation dictionaries staged: ${hyphenation.join(', ')}`);
}

async function main() {
  const targetDir = process.argv[2];
  if (!targetDir) {
    console.error('usage: stage-dictionaries.mjs <target dir>');
    process.exit(1);
  }
  await stageDictionaries(defaultProjectRoot, path.resolve(targetDir));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
