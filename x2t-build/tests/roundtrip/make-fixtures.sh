#!/usr/bin/env bash
# Writes again the 23 files of src/, the ones verify.sh runs the ODF round trip on.
# They are kept in the repository so that every platform converts the same bytes;
# run this only to add a file or to change one, on Linux, and commit the result.
# Twenty files come from the generators of tools/odf-fidelity; LibreOffice writes
# the other three from them: two workbooks and a document with two sections.
# Afterwards run verify.sh on Linux, look at what changed in its roundtrip.md and
# copy it over expected.md.
# Usage: make-fixtures.sh
# Needs python-docx, openpyxl, python-pptx, Pillow, lxml and LibreOffice (soffice).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
FIDELITY="$REPO/tools/odf-fidelity"
SRC="$HERE/src"

if ! command -v soffice > /dev/null; then
    echo "ERROR: LibreOffice is not installed (packages libreoffice-writer, libreoffice-calc)" >&2
    exit 1
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
rm -rf "$SRC"
mkdir -p "$SRC"
BASE_DECK="$REPO/tests/corpus/slides.pptx" python3 "$FIDELITY/gen_fixtures.py" "$SRC" > /dev/null
python3 "$FIDELITY/gen_extra.py" "$SRC"
python3 "$FIDELITY/gen_page_fields.py" "$SRC"
python3 "$FIDELITY/gen_sections.py" "$SRC"

convert() { # SOURCE FORMAT NAME
    soffice "-env:UserInstallation=file://$TMP/profile" --headless --convert-to "$2" --outdir "$TMP" "$SRC/$1" > /dev/null 2>&1
    mv "$TMP/${1%.*}.$2" "$SRC/$3.$2"
}
convert pct.xlsx ods pct-lo
convert numfmt.xlsx ods numfmt-lo
convert two-sections-landscape.docx odt two-sections-lo

echo "$(ls "$SRC" | wc -l | tr -d ' ') files in $SRC"
