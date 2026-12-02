#!/usr/bin/env bash
# Checks a built x2t against the official one, with the files of tools/odf-fidelity:
#   - it starts and prints the expected version,
#   - the PAGE field test passes (tests/test_page_field.py),
#   - the ODF round trip, compared feature by feature (check_fixes.py) between
#       official  the official zip,
#       own       the folder package.sh made,
#       swap      the official zip with only its x2t executable replaced by ours.
# Writes OUT_DIR/report.md. Fails when the version or the PAGE test of own is wrong.
# Usage: verify.sh OWN_DIR OFFICIAL_DIR OUT_DIR
# Needs python-docx, openpyxl, python-pptx, Pillow and lxml; LibreOffice adds three files.
set -uo pipefail

OWN="$(cd "$1" && pwd)"
OFFICIAL="$(cd "$2" && pwd)"
OUT="$(mkdir -p "$3" && cd "$3" && pwd)"
REPO="$(cd "$(dirname "$0")/.." && pwd)"
FIDELITY="$REPO/tools/odf-fidelity"
EXPECTED_VERSION="10.0.0.169"
REPORT="$OUT/report.md"
FAILED=0

# The scripts look for the executable under the name the app gives it.
stage() { # SRC DST
    rm -rf "$2"
    cp -a "$1" "$2"
    [ -f "$2/x2t-x86_64-unknown-linux-gnu" ] || cp "$2/x2t" "$2/x2t-x86_64-unknown-linux-gnu"
}
stage "$OFFICIAL" "$OUT/x2t-official"
stage "$OWN" "$OUT/x2t-own"
stage "$OFFICIAL" "$OUT/x2t-swap"
cp "$OWN/x2t" "$OUT/x2t-swap/x2t"
cp "$OWN/x2t" "$OUT/x2t-swap/x2t-x86_64-unknown-linux-gnu"

version_of() { (cd "$1" && LD_LIBRARY_PATH="$1" ./x2t < /dev/null 2>&1 || true) | tr -d '\r' | grep -m1 -o "Version: .*" | sed 's/[[:space:]]*$//'; }
max_symbol() { objdump -T "$1" 2>/dev/null | { grep -oE "$2_[0-9]+(\.[0-9]+)*" || true; } | sort -uV | tail -1; }

{
    echo "## x2t check"
    echo
    echo "| | official | own | swap (official libraries, our x2t) |"
    echo "|---|---|---|---|"
    echo "| version line | $(version_of "$OUT/x2t-official") | $(version_of "$OUT/x2t-own") | $(version_of "$OUT/x2t-swap") |"
    echo "| x2t size (bytes) | $(stat -c %s "$OUT/x2t-official/x2t") | $(stat -c %s "$OUT/x2t-own/x2t") | same as own |"
    echo "| x2t sha256 | $(sha256sum "$OUT/x2t-official/x2t" | cut -c1-16)… | $(sha256sum "$OUT/x2t-own/x2t" | cut -c1-16)… | same as own |"
    echo "| x2t highest GLIBC / GLIBCXX | $(max_symbol "$OUT/x2t-official/x2t" GLIBC) / $(max_symbol "$OUT/x2t-official/x2t" GLIBCXX) | $(max_symbol "$OUT/x2t-own/x2t" GLIBC) / $(max_symbol "$OUT/x2t-own/x2t" GLIBCXX) | same as own |"
    echo "| files, total size | $(find "$OFFICIAL" -type f | wc -l), $(du -sh "$OFFICIAL" | cut -f1) | $(find "$OWN" -type f | wc -l), $(du -sh "$OWN" | cut -f1) | |"
    echo
    echo "Highest GLIBC symbol version needed by each library (official / own):"
    echo
    for f in "$OUT"/x2t-own/*.so*; do
        name="$(basename "$f")"
        echo "- $name: $(max_symbol "$OUT/x2t-official/$name" GLIBC) / $(max_symbol "$f" GLIBC)"
    done
    echo
} > "$REPORT"

if [ "$(version_of "$OUT/x2t-own")" != "Version: $EXPECTED_VERSION" ]; then
    echo "ERROR: own x2t does not report version $EXPECTED_VERSION" | tee -a "$REPORT"
    FAILED=1
fi

for build in official own swap; do
    {
        echo "## PAGE field test: $build"
        echo
        python3 "$REPO/x2t-build/tests/test_page_field.py" "$OUT/x2t-$build" "$OUT/page-field-$build" 2>&1
        STATUS=$?
        echo
        echo "exit code $STATUS"
        echo
    } >> "$REPORT"
    if [ "$build" = "own" ] && [ "$STATUS" -ne 0 ]; then
        echo "ERROR: the PAGE field test fails with our x2t"
        FAILED=1
    fi
done

# Round trip of the phase 1 files.
SRC="$OUT/src"
rm -rf "$SRC"
mkdir -p "$SRC"
BASE_DECK="$REPO/tests/corpus/slides.pptx" python3 "$FIDELITY/gen_fixtures.py" "$SRC" > /dev/null
python3 "$FIDELITY/gen_extra.py" "$SRC"
python3 "$FIDELITY/gen_page_fields.py" "$SRC"
if command -v soffice > /dev/null; then
    # Files written by LibreOffice, read by x2t: two percentage and number format
    # workbooks and a document with two sections.
    LO_PROFILE="-env:UserInstallation=file://$OUT/lo-profile"
    for pair in "pct.xlsx ods pct-lo" "numfmt.xlsx ods numfmt-lo" "two-sections-landscape.docx odt two-sections-lo"; do
        set -- $pair
        mkdir -p "$OUT/lo"
        if soffice "$LO_PROFILE" --headless --convert-to "$2" --outdir "$OUT/lo" "$SRC/$1" > /dev/null 2>&1; then
            mv "$OUT/lo/${1%.*}.$2" "$SRC/$3.$2"
        else
            echo "LibreOffice could not convert $1" >> "$REPORT"
        fi
    done
else
    echo "LibreOffice is not installed: the three files it writes are left out." >> "$REPORT"
fi
NAMES="$(cd "$SRC" && ls)"

for build in official own swap; do
    if ! (cd "$SRC" && python3 "$FIDELITY/roundtrip.py" "$OUT/x2t-$build" "$OUT/rt-$build" $NAMES) > "$OUT/roundtrip-$build.log" 2>&1; then
        echo "ERROR: the round trip of $build failed: $(tail -3 "$OUT/roundtrip-$build.log")" | tee -a "$REPORT"
        FAILED=1
    fi
done

echo "## ODF round trip, $(echo "$NAMES" | wc -w) files" >> "$REPORT"
echo >> "$REPORT"
if ! python3 "$REPO/x2t-build/check_fixes.py" "official=$OUT/rt-official" "own=$OUT/rt-own" "swap=$OUT/rt-swap" \
        -- $NAMES >> "$REPORT" 2>&1; then
    echo "ERROR: check_fixes.py failed"
    FAILED=1
fi

echo "Report: $REPORT"
exit "$FAILED"
