#!/usr/bin/env bash
# Checks a built x2t against the official one, on Linux, on macOS and on Windows
# (under Git Bash):
#   - it starts and prints the expected version,
#   - on macOS, it loads the frameworks of its own folder and nothing else (verify-macos.sh),
#   - on Windows, it asks for the DLLs the official one asks for and loads them
#     from its own folder (verify-windows.sh),
#   - the tests of the patches pass (tests/test_page_field.py, tests/test_header_drawing.py,
#     tests/test_body_placeholder.py, tests/test_page_break.py, tests/test_time_formats.py,
#     tests/test_keep_with_next.py, tests/test_notes_master.py, tests/test_style_parent_cycle.py,
#     tests/test_rtf_formfield.py, tests/test_currency_bracket.py, tests/test_vml_textbox_revisions.py,
#     tests/test_vml_textbox_nested.py, tests/test_odp_language.py, tests/test_ods_row_gaps.py,
#     tests/test_odp_integrity.py),
#   - the ODF round trip of the 23 files of tests/roundtrip/src, compared feature by
#     feature (check_fixes.py) between
#       official  the official zip,
#       own       the folder with our x2t,
#       swap      the official zip with only its x2t executable replaced by ours.
#     swap is left out when the libraries of own are already the official ones,
#     which is what the short route packages. Then the result has to be
#     tests/roundtrip/expected.md, the same on every platform,
#   - a mutation check of that comparison: two cells that swap their currency
#     formats have to show (tests/test_format_swap.py).
# Writes OUT_DIR/report.md, and OUT_DIR/roundtrip.md with the round trip part alone.
# Fails when the version, a test or the round trip of own is wrong.
# Usage: verify.sh OWN_DIR OFFICIAL_DIR OUT_DIR
# Needs python-docx, openpyxl, python-pptx and lxml.
# Environment:
#   X2T_EMULATOR   command that runs an x2t of another architecture, for example
#                  "qemu-aarch64-static -L WORK/build_tools/tools/linux/sysroot/ubuntu16-arm64-sysroot"
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/lib.sh"
OWN="$(abs_dir "$1")"
OFFICIAL="$(abs_dir "$2")"
OUT="$(mkdir -p "$3" && abs_dir "$3")"
HERE="$(abs_dir "$HERE")"
REPO="$(abs_dir "$HERE/..")"
PYTHON="$(python_cmd)"
FIDELITY="$REPO/tools/odf-fidelity"
ROUNDTRIP="$HERE/tests/roundtrip"
EXPECTED_VERSION="10.0.0.169"
REPORT="$OUT/report.md"
FAILED=0
# The scripts look for the executable under this name, on every architecture.
SCRIPT_NAME="x2t-x86_64-unknown-linux-gnu"
# What the name of the executable ends in: .exe on Windows.
EXE=""

# What depends on the system: host_name, binary_rows, own_libraries_are_official,
# library_notes and platform_checks.
# The machine of the host; verify-windows.sh has its own.
host_machine() { uname -m; }
if [ "$(uname -s)" = "Darwin" ]; then
    . "$HERE/verify-macos.sh"
elif is_windows; then
    . "$HERE/verify-windows.sh"
else
    . "$HERE/verify-linux.sh"
fi

# Gives the x2t of a folder the name the scripts look for.
name_for_scripts() { # DIR
    cp "$1/x2t$EXE" "$1/$SCRIPT_NAME$EXE"
    if [ -n "$EXE" ]; then
        # The scripts look whether the name without .exe exists, and Windows then
        # starts either file. cat, because cp would add .exe to the name.
        cat "$1/x2t$EXE" > "$1/$SCRIPT_NAME"
    fi
}

stage() { # SRC DST
    rm -rf "$2"
    cp -a "$1" "$2"
    if [ -n "${X2T_EMULATOR:-}" ]; then
        mv "$2/x2t" "$2/x2t.real"
        printf '#!/bin/sh\nexec %s "$(dirname "$0")/x2t.real" "$@"\n' "$X2T_EMULATOR" > "$2/x2t"
        chmod +x "$2/x2t"
    fi
    name_for_scripts "$2"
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
    cp "$OUT/x2t-own/x2t$EXE" "$OUT/x2t-swap/x2t$EXE"
    name_for_scripts "$OUT/x2t-swap"
    [ ! -f "$OUT/x2t-own/x2t.real" ] || cp "$OUT/x2t-own/x2t.real" "$OUT/x2t-swap/x2t.real"
fi

version_of() { (cd "$1" && LD_LIBRARY_PATH="$1" "./x2t$EXE" < /dev/null 2>&1 || true) | tr -d '\r' | grep -m1 -o "Version: .*" | sed 's/[[:space:]]*$//'; }
file_count() { find "$1" -type f | wc -l | tr -d ' '; }

{
    echo "## x2t check"
    echo
    echo "- Host: $(host_machine), $(host_name)${X2T_EMULATOR:+, x2t run with ${X2T_EMULATOR%% *}}"
    echo "- Libraries of own: $LIBRARIES"
    echo
    echo "| | official | own |"
    echo "|---|---|---|"
    echo "| version line | $(version_of "$OUT/x2t-official") | $(version_of "$OUT/x2t-own") |"
    echo "| x2t size (bytes) | $(size_of "$OFFICIAL/x2t$EXE") | $(size_of "$OWN/x2t$EXE") |"
    echo "| x2t sha256 | $(sha256_of "$OFFICIAL/x2t$EXE") | $(sha256_of "$OWN/x2t$EXE") |"
    binary_rows "$OFFICIAL" "$OWN"
    echo "| files, total size | $(file_count "$OFFICIAL"), $(du -sh "$OFFICIAL" | cut -f1) | $(file_count "$OWN"), $(du -sh "$OWN" | cut -f1) |"
    echo
    if [ "$BUILDS" != "official own" ]; then
        library_notes
    fi
} > "$REPORT"

if [ "$(version_of "$OUT/x2t-own")" != "Version: $EXPECTED_VERSION" ]; then
    echo "ERROR: own x2t does not report version $EXPECTED_VERSION" | tee -a "$REPORT"
    FAILED=1
fi

if ! platform_checks "$OUT" >> "$REPORT"; then
    echo "ERROR: the check of this system fails with our x2t; see the report"
    FAILED=1
fi

# Runs a test of x2t-build/tests with each build; our x2t has to pass it.
run_test() { # TITLE SCRIPT WORK_PREFIX
    local build status
    for build in $BUILDS; do
        {
            echo "## $1: $build"
            echo
            # tr: the Python of Windows ends its lines with CR LF.
            "$PYTHON" "$REPO/x2t-build/tests/$2" "$OUT/x2t-$build" "$OUT/$3-$build" 2>&1 | tr -d '\r'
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
run_test "Body placeholder test" test_body_placeholder.py body-placeholder
run_test "ODP proofing language test" test_odp_language.py odp-language
run_test "ODP slide integrity test" test_odp_integrity.py odp-integrity
run_test "Page break test" test_page_break.py page-break
run_test "Time format test" test_time_formats.py time-formats
run_test "ODS row gap test" test_ods_row_gaps.py ods-row-gaps
run_test "Keep with next test" test_keep_with_next.py keep-with-next
run_test "Notes master test" test_notes_master.py notes-master
run_test "Style parent cycle test" test_style_parent_cycle.py style-parent-cycle
run_test "RTF form field test" test_rtf_formfield.py rtf-formfield
run_test "Currency bracket test" test_currency_bracket.py currency-bracket
run_test "VML text box revisions test" test_vml_textbox_revisions.py vml-revisions
run_test "VML text box nested content test" test_vml_textbox_nested.py vml-nested

# Round trip of the phase 1 files. They are kept in the repository, written once
# on Linux (tests/roundtrip/make-fixtures.sh), so that every platform reads the
# same bytes and none needs LibreOffice.
SRC="$OUT/src"
rm -rf "$SRC"
mkdir -p "$SRC"
cp "$ROUNDTRIP"/src/* "$SRC/"
NAMES="$(cd "$SRC" && LC_ALL=C ls)"

for build in $BUILDS; do
    if ! (cd "$SRC" && "$PYTHON" "$FIDELITY/roundtrip.py" "$OUT/x2t-$build" "$OUT/rt-$build" $NAMES) > "$OUT/roundtrip-$build.log" 2>&1; then
        echo "ERROR: the round trip of $build failed: $(tail -3 "$OUT/roundtrip-$build.log")" | tee -a "$REPORT"
        FAILED=1
    fi
done

RT_ARGS=""
for build in $BUILDS; do
    RT_ARGS="$RT_ARGS $build=$OUT/rt-$build"
done
{
    echo "## ODF round trip, $(echo "$NAMES" | wc -w | tr -d ' ') files"
    echo
} > "$OUT/roundtrip.md"
# Warnings go to a log of their own: they name paths of the host, and
# roundtrip.md has to be the same on every platform.
if ! "$PYTHON" "$REPO/x2t-build/check_fixes.py" $RT_ARGS -- $NAMES 2> "$OUT/check_fixes.log" | tr -d '\r' >> "$OUT/roundtrip.md"; then
    echo "ERROR: check_fixes.py failed: $(tail -3 "$OUT/check_fixes.log")"
    FAILED=1
fi
cat "$OUT/roundtrip.md" >> "$REPORT"

# With swap the table has one more column, and expected.md is not about it.
if [ "$BUILDS" = "official own" ]; then
    if diff -u "$ROUNDTRIP/expected.md" "$OUT/roundtrip.md" > "$OUT/roundtrip.diff"; then
        echo "Round trip: the same as tests/roundtrip/expected.md ($(wc -l < "$OUT/roundtrip.md" | tr -d ' ') lines)" | tee -a "$REPORT"
    else
        echo "ERROR: the round trip is not tests/roundtrip/expected.md; see roundtrip.diff ($(grep -c '^[-+][^-+]' "$OUT/roundtrip.diff") lines differ)" | tee -a "$REPORT"
        FAILED=1
    fi
fi

# Mutation check: two cells of our round trip that swap their currency formats
# have to change the table above, or a wrong format could pass as expected.md.
{
    echo
    echo "## Format swap check"
    echo
    "$PYTHON" "$HERE/tests/test_format_swap.py" "$OUT/rt-official" "$OUT/rt-own" "$OUT/format-swap" 2>&1 | tr -d '\r'
    echo
} > "$OUT/format-swap.md"
cat "$OUT/format-swap.md" >> "$REPORT"
if grep -q "^OK: " "$OUT/format-swap.md"; then
    echo "Format swap: $(grep "^OK: " "$OUT/format-swap.md")" | tee -a "$REPORT"
else
    echo "ERROR: the format swap check fails; see format-swap.md" | tee -a "$REPORT"
    FAILED=1
fi

echo "Report: $REPORT"
exit "$FAILED"
