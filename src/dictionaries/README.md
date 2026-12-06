# Spellcheck and hyphenation dictionaries

Two kinds of dictionary live here, served from the root of the frontend:

- **Spellcheck** (Hunspell), for the spellcheck worker
  (`sdkjs/common/spell/spell/spell.js`): `dictionaries/<lang>/<lang>.aff` and
  `dictionaries/<lang>/<lang>.dic`.
- **Hyphenation** patterns, for sdkjs's automatic hyphenation:
  `dictionaries/<lang>/hyph_<lang>.dic`, requested through
  `AscDesktopEditor.getDictionariesPath()`.

Both layouts are what sdkjs builds internally and are not configurable. `<lang>`
is the `name` that `AscCommon.spellcheckGetLanguages()` publishes for the
document language's LCID (for example `de_CH` for 2055).

This directory is unrelated to the `dictionaries/` directory at the repository
root, which belongs to the x2t / DoctRenderer converter.

## The two lists

- `manifest.json` lists the **spellcheck** folders. The bridge reads it at
  runtime and offers exactly these languages to the spellchecker.
- `hyphenation.json` lists the **hyphenation** folders. Nothing reads it at
  runtime (sdkjs asks for a file by name and gets a 404 when there is none); it
  exists so the build can check that every folder is there for a reason.

A folder may be in both lists (`en_US`, `es_ES`). The build fails if a list
names a folder that is not here, if a folder here is in neither list, if a
spellcheck folder lacks `<lang>.aff` or `<lang>.dic`, or if a hyphenation folder
lacks `hyph_<lang>.dic`. A language with only hyphenation is therefore never
offered to the spellchecker.

## Provenance

Copied verbatim from https://github.com/Euro-Office/dictionaries at commit
`e7e25ba183a5cd24427256a6c3f20f1749894f33`. Nothing here is generated or
edited: to refresh a dictionary, copy the folder again from a newer commit and
update the SHA above.

Deliberately not copied:

- The thesaurus files of `en_US` (`en_US_thes.dat`, `en_US_thes.idx`, about
  15 MB). Nothing in the application reads them.
- The spellcheck `.aff`/`.dic` of every language that only ships hyphenation,
  including `ru_RU/ru_RU_oo3.aff` and `ru_RU/ru_RU_oo3.dic` (3.5 MB).
- `sl_SI/hyph_sl_SI.dic.bak`, an older copy of the patterns.
- The folders `de_AT`, `de_CH` and `nn_NO`: see the aliases below.

## Hyphenation aliases

Three languages sdkjs asks for are answered with another folder's patterns by
the `ascdesktop` handler (`src-tauri/src/dictionaries.rs`, `HYPHENATION_ALIASES`):

| Requested | Served from | Why |
|---|---|---|
| `de_AT/hyph_de_AT.dic` | `de_DE/hyph_de_DE.dic` | upstream file differs only in two header comment lines (file name and language) |
| `de_CH/hyph_de_CH.dic` | `de_DE/hyph_de_DE.dic` | same as `de_AT` |
| `nn_NO/hyph_nn_NO.dic` | `nb_NO/hyph_nb_NO.dic` | upstream file is byte-for-byte identical |

The alias only applies to the bundled copy. A user folder named `de_CH` (or
`de_AT`, `nn_NO`) in the app data `dictionaries/` directory still wins with its
own name. The licence files of the three upstream folders are identical to those
of `de_DE` and `nb_NO`, which ship.

## Licences

Each folder carries its own licence and README files, copied along with the
dictionary; they must stay with it. They are not served to the editor: the
production build copies only the two lists and the dictionary files, so these
texts are not embedded in the executable. Instead
`scripts/dictionary-notices.mjs` gathers them into one notices file,
`src-tauri/licenses/dictionaries.txt`, which the installers place next to the
program. The file is committed; `node scripts/test-dictionary-notices.mjs`
fails when it differs from what the script writes. The licence of the
hyphenation patterns, as the folder states it:

| Folder | Hyphenation licence | Files |
|---|---|---|
| `bg_BG` | see files | `COPYING`, `README_hyph_bg_BG.txt`, `Readme_bg_BG.txt` |
| `ca_ES` | GPL-3.0+ / LGPL-3.0+ | `README_hyph_ca_ES.txt`, `ca_ES_Catalan.txt` |
| `cs_CZ` | see files | `cs_CZ_Czech.txt` |
| `da_DK` | LGPL | `README_hyph_da_DK.txt`, `da_DK_Danish.txt` |
| `de_DE` | LPPL; OpenOffice.org adaption LGPL-2+ | `COPYING_*`, `README_hyph_de.txt` |
| `el_GR` | LGPL | `README_hyph_el_GR.txt`, `el_GR_Greek.txt` |
| `en_AU`, `en_GB` | see files | `README_en_*.txt`, `license.txt`, `WordNet_license.txt` |
| `en_US` | BSD-style | `README_hyph_en_US.txt`, `README_en_US.txt`, `license.txt`, `WordNet_license.txt` |
| `es_ES` | GPL-3.0+ / LGPL-3.0+ / MPL-1.1 | `LICENSE.md` and the full texts beside it, `README_hyph_es_ES.txt` |
| `fr_FR` | LPPL; LibreOffice adaption LGPL | `README_hyph_fr_FR.txt`, `fr_FR_README.txt` |
| `gl_ES` | GPL-3.0 | `README_hyph_gl_ES.txt`, `Readme_gl_ES.txt`, `GPLv3.txt`, `COPYING_th_gl` |
| `hr_HR` | LGPL | `README_hyph_hr_HR.txt`, `Readme_hr_HR.txt` |
| `hu_HU` | MPL / GPL / LGPL | `README_hyph_hu_HU.txt`, `README_hu_HU.txt`, `LEIRAS.txt` |
| `id_ID` | see files | `LICENSE-dict`, `LICENSE-thes`, `README_id_ID.txt` |
| `it_IT` | LGPL | `README_hyph_it_IT.txt`, `it_IT.txt`, `it_IT_COPYING`, `it_IT_license.txt`, `thes_gpl.txt` |
| `lv_LV` | GPL | `README_hyph_lv_LV.txt`, `license.txt`, `lv_LV_license.txt` |
| `mn_MN` | LPPL-1.3+ | `Readme_mn_MN.txt` |
| `nb_NO` | GPL | `COPYING`, `README_hyph_nb_NO.txt`, `nb_NO_Norwegian_Bokmal.txt` |
| `nl_NL` | BSD or CC-BY-3.0 | `license_en_EN.txt`, `nl_NL_Dutch.txt` |
| `pl_PL` | see files | `pl_PL_Polish.txt` |
| `pt_BR` | see files | `README_hyph_pt_BR.txt`, `README_pt_BR.TXT`, `license-thes.readme` |
| `pt_PT` | GPL | `README_hyph_pt_PT.txt`, `README_pt_PT.txt`, `LICENSES.txt` |
| `ro_RO` | GPL-2+ | `COPYING.GPL`, `COPYING.LGPL`, `COPYING.MPL`, `ro_RO_Romanian.txt` |
| `ru_RU` | none stated upstream | (no licence file in the upstream folder) |
| `sk_SK` | see files | `LICENSE.txt`, `sk_SK_Slovak.txt` |
| `sl_SI` | LPPL; OpenOffice.org adaption LGPL/GPL | `README_hyph_sl_SI.txt`, `Readme_sl_SI.txt` |
| `sr_Cyrl_RS`, `sr_Latn_RS` | see files | `Readme_sr_*.txt` |
| `sv_SE` | MPL / LGPL-3.0+ | `LICENSE_en_US.txt`, `LICENSE_sv_SE.txt`, `README_hyph_sv_SE.txt`, `sv_SE_Swedish.txt` |
| `uk_UA` | GPL | `README_hyph_uk_UA.txt`, `README_uk_UA.txt`, `README_th_uk_UA.txt` |

"see files" means the folder states it only in prose or in several places; read
the files listed.

## Adding a language

1. Copy the language folder from the upstream repository into this directory,
   licence and README files included, keeping the upstream folder name. Leave
   out what the application does not load (thesauri, and the spellcheck files
   when only hyphenation is wanted).
2. Add the folder name to `manifest.json` if it carries `<lang>.aff` and
   `<lang>.dic`, to `hyphenation.json` if it carries `hyph_<lang>.dic`, or to
   both.
3. Note the new provenance SHA above if it differs.
4. Give the language its English name in `LANGUAGE_NAMES`
   (`scripts/dictionary-notices.mjs`) and run
   `node scripts/dictionary-notices.mjs` to rewrite the notices file.

No code change is needed. At runtime the bridge offers the spellchecker the
languages the manifest names, intersected with the LCID table sdkjs itself
publishes (`AscCommon.spellcheckGetLanguages()`), so a folder whose name is not
one of those (a typo, or a language sdkjs does not know) reaches nothing and is
worth checking against that table before being added. The same holds for
hyphenation: sdkjs only asks for the `name` of a language whose entry has
`"hyphen": true`.

The `<lang>.json` file in each folder is upstream metadata (the LCIDs a folder
serves). It is kept for completeness; the application does not read it.
