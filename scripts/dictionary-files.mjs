// Which files of src/dictionaries the app serves, shared by the production
// build (what it copies), its validation (what it allows) and the notices
// generator (what it lists as distributed). Everything else in a language
// folder is upstream licence, README or metadata text.

// The two folder lists, served from dictionaries/ next to the language folders.
export const DICTIONARY_LISTS = ['manifest.json', 'hyphenation.json'];

// The spellcheck worker loads <lang>.aff and <lang>.dic; sdkjs asks for
// hyph_<lang>.dic. Nothing reads any other file of the folder.
export function servedDictionaryFiles(language, spellcheck, hyphenation) {
  const files = [];
  if (spellcheck.includes(language)) {
    files.push(`${language}.aff`, `${language}.dic`);
  }
  if (hyphenation.includes(language)) {
    files.push(`hyph_${language}.dic`);
  }
  return files;
}

// Upstream metadata (the LCIDs a folder serves): the app does not read it and
// it is not a licence or README text.
export function upstreamMetadataFile(language) {
  return `${language}.json`;
}

// The folders the two lists name, each once, in code order.
export function listedLanguages(spellcheck, hyphenation) {
  return [...new Set([...spellcheck, ...hyphenation])].sort();
}
