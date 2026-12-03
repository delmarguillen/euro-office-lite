#!/usr/bin/env bash
# Checks the zip with our x2t on a Mac, unpacked the way a user unpacks it:
#   - everything but x2t is what the official zip has: the same paths, the same
#     symbolic links and the same bytes;
#   - x2t asks for the same minimum macOS as the official one, looks for the
#     frameworks in its own folder and loads the same ones;
#   - codesign --verify --strict accepts x2t and every framework;
#   - x2t starts with an empty environment and prints its version.
# Usage: check-zip.sh OWN_ZIP OFFICIAL_ZIP
set -uo pipefail

HERE="$(cd "$(dirname "$0")/.." && pwd)"
. "$HERE/lib.sh"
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

# One line per path, but x2t: kind, path, and link target or sha256.
listing() { # DIR
    (cd "$1" && find . -print | LC_ALL=C sort | while IFS= read -r path; do
        if [ "$path" = "./x2t" ]; then
            continue
        elif [ -L "$path" ]; then
            echo "L $path -> $(readlink "$path")"
        elif [ -f "$path" ]; then
            echo "F $path $(sha256_of "$path")"
        else
            echo "D $path"
        fi
    done)
}

min_macos() { # FILE
    otool -l "$1" | awk '
        /cmd LC_BUILD_VERSION/ {key = "minos"; next}
        /cmd LC_VERSION_MIN_MACOSX/ {key = "version"; next}
        key != "" && $1 == key {print $2; exit}'
}

search_paths() { # FILE
    otool -l "$1" | awk '/cmd LC_RPATH$/ {getline; getline; print $2}'
}

libraries() { # FILE: the names it loads, without their versions
    otool -L "$1" | tail -n +2 | sed -E 's/^[[:space:]]+//; s/ \(compatibility version.*$//'
}

listing "$OWN" > "$TMP/own.txt"
listing "$OFFICIAL" > "$TMP/official.txt"
if diff "$TMP/official.txt" "$TMP/own.txt" > "$TMP/listing.diff"; then
    echo "Everything but x2t: $(wc -l < "$TMP/own.txt" | tr -d ' ') paths, $(grep -c '^L' "$TMP/own.txt") of them symbolic links, the same as in the official zip"
else
    fail "the zip differs from the official one in more than x2t:"
    head -20 "$TMP/listing.diff"
fi

echo "x2t: $(size_of "$OWN/x2t") bytes, sha256 $(sha256_of "$OWN/x2t"), $(lipo -archs "$OWN/x2t")"
echo "Minimum macOS: $(min_macos "$OWN/x2t"); the official x2t: $(min_macos "$OFFICIAL/x2t")"
if [ "$(min_macos "$OWN/x2t")" != "$(min_macos "$OFFICIAL/x2t")" ]; then
    fail "x2t does not ask for the minimum macOS of the official one"
fi

echo "Search paths: $(search_paths "$OWN/x2t" | paste -sd ' ' -); the official x2t: $(search_paths "$OFFICIAL/x2t" | paste -sd ' ' -)"
if ! search_paths "$OWN/x2t" | grep -qx "@executable_path"; then
    fail "x2t does not look for the frameworks in its own folder (@executable_path)"
fi

if [ "$(libraries "$OWN/x2t")" = "$(libraries "$OFFICIAL/x2t")" ]; then
    echo "Libraries: $(libraries "$OWN/x2t" | wc -l | tr -d ' '), $(libraries "$OWN/x2t" | grep -c '^@rpath/') of them frameworks of the zip, the same as the official x2t"
else
    fail "x2t does not load the libraries of the official one:"
    diff <(libraries "$OFFICIAL/x2t") <(libraries "$OWN/x2t")
fi

codesign -dvv "$OWN/x2t" 2>&1 | grep -E '^(Identifier|Format|CodeDirectory|Signature|Authority|TeamIdentifier)' | sed 's/^/x2t signature: /'
for item in "$OWN/x2t" "$OWN"/*.framework; do
    if codesign --verify --strict --verbose=2 "$item" > "$TMP/codesign.log" 2>&1; then
        echo "codesign --verify --strict: ok, ${item#"$OWN"/}"
    else
        fail "codesign --verify --strict rejects ${item#"$OWN"/}: $(paste -sd ' ' - < "$TMP/codesign.log")"
        # Tells a fault of ours from one the official zip already has.
        if codesign --verify --strict "$OFFICIAL/${item#"$OWN"/}" 2> /dev/null; then
            echo "  the same path of the official zip is accepted"
        else
            echo "  the same path of the official zip is rejected too"
        fi
    fi
done

VERSION="$(cd "$OWN" && env -i PATH=/usr/bin:/bin HOME="$HOME" ./x2t < /dev/null 2>&1 | tr -d '\r' | grep -m1 -o "Version: .*" | sed 's/[[:space:]]*$//')"
echo "x2t from the unpacked zip, with an empty environment: ${VERSION:-no version line}"
if [ "$VERSION" != "Version: $EXPECTED_VERSION" ]; then
    fail "x2t from the unpacked zip does not report version $EXPECTED_VERSION"
fi

if [ "$FAILED" -eq 0 ]; then
    echo "OK: the zip is the official one with our x2t, signed and ready to run"
fi
exit "$FAILED"
