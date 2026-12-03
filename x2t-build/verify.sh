#!/usr/bin/env bash
# Checks a built x2t against the official one, with the files of tools/odf-fidelity:
#   - it starts and prints the expected version,
#   - the tests of the patches pass (tests/test_page_field.py, tests/test_header_drawing.py),
#   - the ODF round trip, compared feature by feature (check_fixes.py) between
#       official  the official zip,
#       own       the folder with our x2t,
#       swap      the official zip with only its x2t executable replaced by ours.
#     swap is left out when the libraries of own are already the official ones,
#     which is what the short route packages.
# Writes OUT_DIR/report.md, and OUT_DIR/roundtrip.md with the round trip part alone,
# to compare two platforms. Fails when the version or a test of own is wrong.
# Usage: verify.sh OWN_DIR OFFICIAL_DIR OUT_DIR
# Needs python-docx, openpyxl, python-pptx, Pillow and lxml; LibreOffice adds three files.
# Environment:
#   X2T_EMULATOR   command that runs an x2t of another architecture, for example
#                  "qemu-aarch64-static -L WORK/build_tools/tools/linux/sysroot/ubuntu16-arm64-sysroot"
set -uo pipefail

OWN="$(cd "$1" && pwd)"
OFFICIAL="$(cd "$2" && pwd)"
OUT="$(mkdir -p "$3" && cd "$3" && pwd)"
REPO="$(cd "$(dirname "$0")/.." && pwd)"
FIDELITY="$REPO/tools/odf-fidelity"
EXPECTED_VERSION="10.0.0.169"
REPORT="$OUT/report.md"
FAILED=0
# The scripts look for the executable under this name, on every architecture.
SCRIPT_NAME="x2t-x86_64-unknown-linux-gnu"

stage() { # SRC DST
    rm -rf "$2"
    cp -a "$1" "$2"
    if [ -n "${X2T_EMULATOR:-}" ]; then
        mv "$2/x2t" "$2/x2t.real"
        printf '#!/bin/sh\nexec %s "$(dirname "$0")/x2t.real" "$@"\n' "$X2T_EMULATOR" > "$2/x2t"
        chmod +x "$2/x2t"
    fi
    cp "$2/x2t" "$2/$SCRIPT_NAME"
}

own_libraries_are_official() {
    local f
    for f in "$OWN"/*.so*; do
        cmp -s "$f" "$OFFICIAL/$(basename "$f")" || return 1
    done
}

BUILDS="official own"
stage "$OFFICIAL" "$OUT/x2t-official"
stage "$OWN" "$OUT/x2t-own"
if own_libraries_are_official; then
    LIBRARIES="the official ones, byte for byte"
else
    LIBRARIES="our own; swap is the official zip with our x2t"
    BUILDS="official own swap"
    stage "$OFFICIAL" "$OUT/x2t-swap"
    cp "$OUT/x2t-own/x2t" "$OUT/x2t-swap/x2t"
    cp "$OUT/x2t-own/x2t" "$OUT/x2t-swap/$SCRIPT_NAME"
    [ ! -f "$OUT/x2t-own/x2t.real" ] || cp "$OUT/x2t-own/x2t.real" "$OUT/x2t-swap/x2t.real"
fi

version_of() { (cd "$1" && LD_LIBRARY_PATH="$1" ./x2t < /dev/null 2>&1 || true) | tr -d '\r' | grep -m1 -o "Version: .*" | sed 's/[[:space:]]*$//'; }
max_symbol() { objdump -T "$1" 2>/dev/null | { grep -oE "$2_[0-9]+(\.[0-9]+)*" || true; } | sort -uV | tail -1; }
elf_machine() { readelf -h "$1" 2>/dev/null | sed -n 's/^ *Machine: *//p'; }

{
    echo "## x2t check"
    echo
    echo "- Host: $(uname -m), $(. /etc/os-release && echo "$PRETTY_NAME")${X2T_EMULATOR:+, x2t run with ${X2T_EMULATOR%% *}}"
    echo "- Libraries of own: $LIBRARIES"
    echo
    echo "| | official | own |"
    echo "|---|---|---|"
    echo "| version line | $(version_of "$OUT/x2t-official") | $(version_of "$OUT/x2t-own") |"
    echo "| x2t machine | $(elf_machine "$OFFICIAL/x2t") | $(elf_machine "$OWN/x2t") |"
    echo "| x2t size (bytes) | $(stat -c %s "$OFFICIAL/x2t") | $(stat -c %s "$OWN/x2t") |"
    echo "| x2t sha256 | $(sha256sum "$OFFICIAL/x2t" | cut -d' ' -f1) | $(sha256sum "$OWN/x2t" | cut -d' ' -f1) |"
    echo "| x2t highest GLIBC / GLIBCXX | $(max_symbol "$OFFICIAL/x2t" GLIBC) / $(max_symbol "$OFFICIAL/x2t" GLIBCXX) | $(max_symbol "$OWN/x2t" GLIBC) / $(max_symbol "$OWN/x2t" GLIBCXX) |"
    echo "| files, total size | $(find "$OFFICIAL" -type f | wc -l), $(du -sh "$OFFICIAL" | cut -f1) | $(find "$OWN" -type f | wc -l), $(du -sh "$OWN" | cut -f1) |"
    echo
    if [ "$BUILDS" != "official own" ]; then
        echo "Highest GLIBC symbol version needed by each library (official / own):"
        echo
        for f in "$OWN"/*.so*; do
            name="$(basename "$f")"
            echo "- $name: $(max_symbol "$OFFICIAL/$name" GLIBC) / $(max_symbol "$f" GLIBC)"
        done
        echo
    fi
} > "$REPORT"

if [ "$(version_of "$OUT/x2t-own")" != "Version: $EXPECTED_VERSION" ]; then
    echo "ERROR: own x2t does not report version $EXPECTED_VERSION" | tee -a "$REPORT"
    FAILED=1
fi

# Runs a test of x2t-build/tests with each build; our x2t has to pass it.
run_test() { # TITLE SCRIPT WORK_PREFIX
    local build status
    for build in $BUILDS; do
        {
            echo "## $1: $build"
            echo
            python3 "$REPO/x2t-build/tests/$2" "$OUT/x2t-$build" "$OUT/$3-$build" 2>&1
            status=$?
            echo
            echo "exit code $status"
            echo
        } >> "$REPORT"
        if [ "$build" = "own" ] && [ "$status" -ne 0 ]; then
            echo "ERROR: $1 fails with our x2t"
            FAILED=1
        fi
    done
}
run_test "PAGE field test" test_page_field.py page-field
run_test "Header drawing test" test_header_drawing.py header-drawing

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

for build in $BUILDS; do
    if ! (cd "$SRC" && python3 "$FIDELITY/roundtrip.py" "$OUT/x2t-$build" "$OUT/rt-$build" $NAMES) > "$OUT/roundtrip-$build.log" 2>&1; then
        echo "ERROR: the round trip of $build failed: $(tail -3 "$OUT/roundtrip-$build.log")" | tee -a "$REPORT"
        FAILED=1
    fi
done

RT_ARGS=""
for build in $BUILDS; do
    RT_ARGS="$RT_ARGS $build=$OUT/rt-$build"
done
{
    echo "## ODF round trip, $(echo "$NAMES" | wc -w) files"
    echo
} > "$OUT/roundtrip.md"
# Warnings go to a log of their own: they name paths of the host, and
# roundtrip.md has to be the same on every platform.
if ! python3 "$REPO/x2t-build/check_fixes.py" $RT_ARGS -- $NAMES >> "$OUT/roundtrip.md" 2> "$OUT/check_fixes.log"; then
    echo "ERROR: check_fixes.py failed: $(tail -3 "$OUT/check_fixes.log")"
    FAILED=1
fi
cat "$OUT/roundtrip.md" >> "$REPORT"

echo "Report: $REPORT"
exit "$FAILED"
