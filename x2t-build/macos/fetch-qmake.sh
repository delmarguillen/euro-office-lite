#!/usr/bin/env bash
# Puts qmake and its mkspecs where build_x2t.py tells build_tools that Qt is.
# build_tools only needs qmake from Qt: the core projects use no Qt library.
# ONLYOFFICE-data/build_tools_data has no Qt for macOS, so qmake comes from the
# Homebrew bottle of qt@5, downloaded from ghcr.io by its sha256. Only two paths
# of the bottle are unpacked: bin/qmake, which loads system libraries alone and
# finds its mkspecs from its own place, and mkspecs/.
# Usage: fetch-qmake.sh WORK PLATFORM      (PLATFORM is mac_64 or mac_arm64)
set -euo pipefail

WORK="$(cd "$1" && pwd)"
PLATFORM="$2"
. "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

# Bottles of qt@5 5.15.19 for macOS 14, listed at
# https://formulae.brew.sh/api/formula/qt@5.json on 2026-12-03. They run on later systems.
QT_VERSION="5.15.19"
case "$PLATFORM" in
    mac_arm64) BOTTLE_SHA256="06e23a0b11dae387d4267b7f497cf57d64373094a876fdfefe1672b935976c58" ;;
    mac_64) BOTTLE_SHA256="0811fdc7dce91d28f6c031079ec24e85f1f3bfbccbc66415e98aef7581d44e96" ;;
    *) echo "ERROR: unknown platform $PLATFORM (mac_64 or mac_arm64)" >&2; exit 1 ;;
esac
BOTTLE_URL="https://ghcr.io/v2/homebrew/core/qt/5/blobs/sha256:$BOTTLE_SHA256"

# build_tools reads the Qt version from the name of this folder, and looks for
# the compiler folder clang_64 inside it.
QT="$WORK/build_tools/tools/mac/qt/$QT_VERSION/clang_64"
QMAKE="$QT/bin/qmake"

if [ ! -x "$QMAKE" ]; then
    echo "Fetching qmake $QT_VERSION (Homebrew bottle ${BOTTLE_SHA256:0:12})"
    TMP="$(mktemp -d)"
    trap 'rm -rf "$TMP"' EXIT
    # ghcr.io serves public blobs to this anonymous token, as Homebrew itself asks.
    curl -fL --retry 3 --retry-delay 10 -H "Authorization: Bearer QQ==" -o "$TMP/bottle.tar.gz" "$BOTTLE_URL"
    ACTUAL="$(sha256_of "$TMP/bottle.tar.gz")"
    if [ "$ACTUAL" != "$BOTTLE_SHA256" ]; then
        echo "ERROR: sha256 of the qt@5 bottle is $ACTUAL, expected $BOTTLE_SHA256 ($(size_of "$TMP/bottle.tar.gz") bytes)" >&2
        exit 1
    fi
    tar -xzf "$TMP/bottle.tar.gz" -C "$TMP" "qt@5/$QT_VERSION/bin/qmake" "qt@5/$QT_VERSION/mkspecs"
    rm -rf "$QT"
    mkdir -p "$QT/bin"
    mv "$TMP/qt@5/$QT_VERSION/bin/qmake" "$QMAKE"
    mv "$TMP/qt@5/$QT_VERSION/mkspecs" "$QT/mkspecs"
    chmod 755 "$QMAKE"
fi

# qmake has to run here and to find the mkspecs that were unpacked with it.
"$QMAKE" -v
DATA="$("$QMAKE" -query QT_HOST_DATA)"
if [ ! -f "$DATA/mkspecs/macx-clang/qmake.conf" ]; then
    echo "ERROR: qmake looks for its mkspecs in $DATA/mkspecs, and they are in $QT/mkspecs" >&2
    exit 1
fi
echo "qmake: $QMAKE, sha256 $(sha256_of "$QMAKE"), $(lipo -archs "$QMAKE" 2> /dev/null || echo "?"), mkspecs in $DATA/mkspecs"
echo "Homebrew bottle of qt@5 $QT_VERSION" > "$WORK/qmake-source.txt"
