// Checks that the dictionary staging copies the lists, the spellcheck files and
// the hyphenation files the app serves, and no licence or README text, on a
// small dictionaries tree.
//
// Run: node scripts/test-stage-dictionaries.mjs
import { mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { check, finish } from './bridge-test-harness.mjs';
import { stageDictionaries } from './stage-dictionaries.mjs';

const results = [];

const tree = {
  'manifest.json': '["aa_AA"]',
  'hyphenation.json': '["aa_AA", "bb_BB"]',
  'aa_AA/aa_AA.aff': 'aff',
  'aa_AA/aa_AA.dic': 'dic',
  'aa_AA/hyph_aa_AA.dic': 'patterns A',
  'aa_AA/aa_AA.json': '{"lcid": 1}',
  'aa_AA/COPYING': 'licence A',
  'aa_AA/README_aa.txt': 'readme A',
  'bb_BB/hyph_bb_BB.dic': 'patterns B',
  'bb_BB/bb_BB.json': '{"lcid": 2}',
  'bb_BB/LICENSE': 'licence B',
};

const served = [
  'aa_AA/aa_AA.aff',
  'aa_AA/aa_AA.dic',
  'aa_AA/hyph_aa_AA.dic',
  'bb_BB/hyph_bb_BB.dic',
  'hyphenation.json',
  'manifest.json',
];

async function writeTree(root, files) {
  for (const [relativePath, content] of Object.entries(files)) {
    const filePath = path.join(root, relativePath);
    await mkdir(path.dirname(filePath), { recursive: true });
    await writeFile(filePath, content);
  }
}

async function listFiles(root, prefix = '') {
  const entries = await readdir(path.join(root, prefix), { withFileTypes: true });
  const files = [];
  for (const entry of entries) {
    const relativePath = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      files.push(...await listFiles(root, relativePath));
    } else {
      files.push(relativePath);
    }
  }
  return files.sort();
}

const projectRoot = await mkdtemp(path.join(os.tmpdir(), 'stage-dictionaries-'));
try {
  await writeTree(path.join(projectRoot, 'src', 'dictionaries'), tree);
  // The target does not exist yet, as in a fresh src-dist/.
  const target = path.join(projectRoot, 'out', 'dictionaries');
  await stageDictionaries(projectRoot, target);

  const staged = await listFiles(target);
  check(results, 'only the lists, spellcheck and hyphenation files are staged',
    JSON.stringify(staged) === JSON.stringify(served), staged.join(', '));

  const copied = await readFile(path.join(target, 'aa_AA', 'aa_AA.dic'), 'utf8');
  check(results, 'a staged file keeps its content', copied === 'dic');

  const hyphenation = await readFile(path.join(target, 'bb_BB', 'hyph_bb_BB.dic'), 'utf8');
  check(results, 'a hyphenation-only folder is staged', hyphenation === 'patterns B');
} finally {
  await rm(projectRoot, { recursive: true, force: true });
}

finish(results);
