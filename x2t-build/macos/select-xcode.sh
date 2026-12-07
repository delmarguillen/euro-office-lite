#!/usr/bin/env bash
# Prints the Developer folder of the Xcode to build with, for DEVELOPER_DIR.
# The official x2t was built with the macOS SDK 26.5 (LC_BUILD_VERSION of its x2t).
# Picks, among the Xcodes in /Applications:
#   1. one whose macOS SDK is that version,
#   2. or the one with the highest SDK of the same major version; among several
#      with that SDK, the first by name, which is the oldest Xcode,
#   3. or the Xcode that is selected on the host.
# The list of what is installed and the reason for the choice go to stderr.
# Usage: select-xcode.sh
# Environment:
#   X2T_MACOS_SDK   the SDK version to look for (default 26.5)
#   X2T_XCODE       an Xcode.app to use, without looking any further
set -euo pipefail

WANTED="${X2T_MACOS_SDK:-26.5}"
DEFAULT="$(xcode-select --print-path)"

sdk_of() { # DEVELOPER_DIR
    DEVELOPER_DIR="$1" xcrun --sdk macosx --show-sdk-version 2> /dev/null || true
}

if [ -n "${X2T_XCODE:-}" ]; then
    echo "Xcode: $X2T_XCODE, as X2T_XCODE says" >&2
    echo "$X2T_XCODE/Contents/Developer"
    exit 0
fi

EXACT=""
SAME_MAJOR=""
SAME_MAJOR_MINOR=-1
for app in /Applications/Xcode*.app; do
    developer="$app/Contents/Developer"
    [ -d "$developer" ] || continue
    sdk="$(sdk_of "$developer")"
    echo "  $app: macOS SDK ${sdk:-unknown}" >&2
    [ -n "$sdk" ] || continue
    if [ "$sdk" = "$WANTED" ]; then
        EXACT="$developer"
    fi
    # 26.5 gives 5; a version without a dot counts as .0
    minor="$(echo "$sdk.0" | cut -d. -f2)"
    if [ "${sdk%%.*}" = "${WANTED%%.*}" ] && [ "$minor" -gt "$SAME_MAJOR_MINOR" ]; then
        SAME_MAJOR="$developer"
        SAME_MAJOR_MINOR="$minor"
    fi
done

if [ -n "$EXACT" ]; then
    echo "Xcode: $EXACT, with the macOS SDK $WANTED of the official x2t" >&2
    echo "$EXACT"
    exit 0
fi
if [ -n "$SAME_MAJOR" ]; then
    echo "Xcode: $SAME_MAJOR, with the macOS SDK ${WANTED%%.*}.$SAME_MAJOR_MINOR: none has $WANTED" >&2
    echo "$SAME_MAJOR"
    exit 0
fi
echo "Xcode: $DEFAULT, the one selected on the host: none has a macOS SDK ${WANTED%%.*}" >&2
echo "$DEFAULT"
