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
