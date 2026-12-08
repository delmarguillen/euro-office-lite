#!/usr/bin/env bash
# Checks the zip with our x2t.exe on Windows (under Git Bash), unpacked the way a
# user unpacks it:
#   - everything but x2t.exe is what the official zip has: the same names and
#     the same bytes;
#   - x2t.exe is for the machine of the official one (x64 or arm64) and asks for
#     the DLLs the official one asks for, with the same number of symbols from each;
#   - x2t.exe starts with an environment that has only the Windows folder in
#     PATH, from another working folder, and prints its version: it finds its
#     DLLs because they are next to it. X2T_START_CHECK=0 leaves this out, for
#     an arm64 x2t.exe on an x64 host; the output says so.
# Our x2t.exe has no Authenticode signature; the official one has. Windows
# starts both the same way, and the output says which is which.
# Usage: check-zip.sh OWN_ZIP OFFICIAL_ZIP
set -uo pipefail

HERE="$(cd "$(dirname "$0")/.." && pwd)"
. "$HERE/lib.sh"
PYTHON="$(python_cmd)"
COMPARE="$HERE/windows/compare_official.py"
EXPECTED_VERSION="10.0.0.169"
FAILED=0

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
OWN="$TMP/own"
OFFICIAL="$TMP/official"
unzip -q "$1" -d "$OWN"
unzip -q "$2" -d "$OFFICIAL"

fail() {
    echo "ERROR: $*"
    FAILED=1
}

# One line per file, but x2t.exe: name and sha256.
listing() { # DIR
    (cd "$1" && find . -type f ! -name x2t.exe | LC_ALL=C sort | while IFS= read -r path; do
        echo "$path $(sha256_of "$path")"
    done)
}

listing "$OWN" > "$TMP/own.txt"
listing "$OFFICIAL" > "$TMP/official.txt"
if diff "$TMP/official.txt" "$TMP/own.txt" > "$TMP/listing.diff"; then
    echo "Everything but x2t.exe: $(wc -l < "$TMP/own.txt" | tr -d ' ') files, the same as in the official zip"
else
    fail "the zip differs from the official one in more than x2t.exe:"
    head -20 "$TMP/listing.diff"
fi

echo "x2t.exe: $(size_of "$OWN/x2t.exe") bytes, sha256 $(sha256_of "$OWN/x2t.exe")"
"$PYTHON" "$COMPARE" --rows "$OFFICIAL/x2t.exe" "$OWN/x2t.exe" | tr -d '\r' \
    | sed -E 's/^\| ([^|]*) \| ([^|]*) \| ([^|]*) \|$/\1: \3; the official x2t.exe: \2/'

"$PYTHON" "$COMPARE" --dependents "$OWN/x2t.exe" | tr -d '\r' > "$TMP/dependents-own.txt"
"$PYTHON" "$COMPARE" --dependents "$OFFICIAL/x2t.exe" | tr -d '\r' > "$TMP/dependents-official.txt"
if [ -s "$TMP/dependents-own.txt" ] && diff "$TMP/dependents-official.txt" "$TMP/dependents-own.txt" > "$TMP/dependents.diff"; then
    ZIP_DLLS=0
    while IFS= read -r line; do
        [ ! -f "$OWN/${line%% *}" ] || ZIP_DLLS=$((ZIP_DLLS + 1))
    done < "$TMP/dependents-own.txt"
    echo "DLLs x2t.exe asks for: $(wc -l < "$TMP/dependents-own.txt" | tr -d ' '), $ZIP_DLLS of them in the zip, the same as the official x2t.exe"
else
    fail "x2t.exe does not ask for the DLLs of the official one:"
    cat "$TMP/dependents.diff"
fi

if [ "${X2T_START_CHECK:-1}" = "0" ]; then
    echo "x2t.exe from the unpacked zip: not started on this host (X2T_START_CHECK=0); the verify job starts it"
    [ "$FAILED" -ne 0 ] || echo "OK: the zip is the official one with our x2t.exe (not started here)"
    exit "$FAILED"
fi

# Windows needs SystemRoot to start a program; PATH has nothing but Windows itself.
WINDOWS_PATH="$(cygpath -u "$SYSTEMROOT")/System32:$(cygpath -u "$SYSTEMROOT")"
VERSION="$(cd / && env -i SYSTEMROOT="$SYSTEMROOT" PATH="$WINDOWS_PATH" "$OWN/x2t.exe" < /dev/null 2>&1 | tr -d '\r' | grep -m1 -o "Version: .*" | sed 's/[[:space:]]*$//')"
echo "x2t.exe from the unpacked zip, with only Windows in PATH and from another folder: ${VERSION:-no version line}"
if [ "$VERSION" != "Version: $EXPECTED_VERSION" ]; then
    fail "x2t.exe from the unpacked zip does not report version $EXPECTED_VERSION"
    (cd / && env -i SYSTEMROOT="$SYSTEMROOT" PATH="$WINDOWS_PATH" "$OWN/x2t.exe" < /dev/null 2>&1 | head -20; echo "exit code $?")
fi

if [ "$FAILED" -eq 0 ]; then
    echo "OK: the zip is the official one with our x2t.exe, which starts from it"
fi
exit "$FAILED"
