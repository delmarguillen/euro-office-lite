# ODF round-trip fidelity (#81)

Measures what a document loses when the app saves it as ODF instead of OOXML,
with the real x2t (scripts/get-x2t-ci.sh) and the parameters the app gives it.

```
BASE_DECK=tests/corpus/slides.pptx python3 tools/odf-fidelity/gen_fixtures.py OUT/src
python3 tools/odf-fidelity/roundtrip.py src-tauri/binaries OUT/rt OUT/src/fidelity.docx OUT/src/fidelity.xlsx OUT/src/fidelity.pptx
python3 tools/odf-fidelity/compare.py OUT/rt fidelity.docx fidelity.xlsx fidelity.pptx
```

- `gen_fixtures.py`: a document, a workbook and a deck with styles, lists,
  tables, images, headers, comments, tracked changes, formulas, conditional
  formats, speaker notes, transitions and an animation. The deck starts from
  `BASE_DECK`: x2t 10.0.0.169 crashes (SIGSEGV) saving an Editor.bin whose
  speaker notes came from python-pptx's own notes master, as PPTX and as ODP.
- `roundtrip.py`: opens each file to Editor.bin, then saves and reopens it
  twice as OOXML and twice as ODF. Both cycles end with an OOXML file written
  by the same x2t writer, so their differences come from the ODF leg.
- `compare.py`: one table per file (source, first save, OOXML cycle, ODF
  cycle); a feature marked ⚠ differs between the two cycles.

Needs python-docx, openpyxl, python-pptx, Pillow and lxml. x2t is looked up as
`x2t-x86_64-unknown-linux-gnu` in the folder given.

## Extra fixtures and cross reads (#113)

```
python3 tools/odf-fidelity/gen_extra.py OUT/src
python3 tools/odf-fidelity/gen_page_fields.py OUT/src-page
python3 tools/odf-fidelity/convert.py X2T_DIR OUT/rt/NAME/odf/s1.odt OUT/cross/Editor.bin
```

- `gen_extra.py`: `two-sections-portrait.docx`, `two-sections-landscape.docx`
  and `two-sections-own-header.docx` (header and footer in the first section;
  the second inherits them or has its own), `page-field-word.docx` (one
  section, a PAGE field with each piece in its own run), `numfmt.xlsx` (12
  number formats) and `pct.xlsx` (`0.0%`, `0%`, `0.00%`).
- `gen_page_fields.py`: the same PAGE field split into runs in seven ways.
  x2t writes the cached result as text next to the field when it shares a run
  with a field character.
- `convert.py`: one conversion, to read with one x2t what another one wrote.

## Checking whether upstream commits apply (`port/`)

They run in a checkout of `core` that has the Euro-Office history and the
ONLYOFFICE tag (a blobless clone with a sparse checkout of `OdfFile` is enough).

- `try-pick.sh WORKTREE COMMIT...`: each commit alone on HEAD.
- `pick-next.sh COMMIT`: one commit on the current branch, sources only, to
  chain commits by hand.
- `sweep.sh WORKTREE`: every fix commit of `FROM..TO` in order on `ONTO`,
  skipping the ones that conflict.
