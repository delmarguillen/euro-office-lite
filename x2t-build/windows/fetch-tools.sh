#!/usr/bin/env bash
# Puts on a Windows host the two tools build_tools needs besides Visual Studio:
#   - qmake and its mkspecs, where build_x2t.py tells build_tools that Qt is.
#     build_tools only needs qmake from Qt: the core projects use no Qt library.
#     They come from the qtbase package of Qt 5.15.2 for MSVC 2019 x64, from the
#     repository of the Qt online installer.
#   - jom, the make that build_tools runs the makefiles with. build_tools downloads
#     the newest one when its folder does not exist; here it is version 1.1.7.
# Both are downloaded once and checked by their sha256.
# For win_arm64 build_tools looks for Qt in msvc2019_arm64. The same qmake goes
# there: it runs on the host, and its mkspecs have win32-arm64-msvc2017, the spec
# build_tools gives the arm64 Qt it builds (build_x2t.py asks for it).
# Usage: fetch-tools.sh WORK [PLATFORM]     (PLATFORM: win_64, default, or win_arm64)
set -euo pipefail

WORK="$(cd "$1" && pwd)"
PLATFORM="${2:-win_64}"
. "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

QT_VERSION="5.15.2"
QT_URL="https://download.qt.io/online/qtsdkrepository/windows_x86/desktop/qt5_5152/qt.qt5.5152.win64_msvc2019_64/5.15.2-0-202011130602qtbase-Windows-Windows_10-MSVC2019-Windows-Windows_10-X86_64.7z"
QT_SHA256="e563de40230295841c2eece26e347de709edc4bf035515cc239cae3c994c9af6"
QMAKE_SHA256="e873ad3a689a0628c3037a6440221dcd2e426395edf14ffa6379612dede26d36"
JOM_URL="https://download.qt.io/official_releases/jom/jom_1_1_7.zip"
JOM_SHA256="4c8af345586a9a08fbfd2f613fcac748226d91a75627aa3581b297dd513046fe"

# build_tools reads the Qt version from the name of this folder, and looks for
# the compiler folder msvc2019_64 inside it.
QT="$WORK/qt/$QT_VERSION/msvc2019_64"
QMAKE="$QT/bin/qmake.exe"
JOM="$WORK/build_tools/tools/win/jom/jom.exe"
SEVENZIP="$WORK/build_tools/tools/win/7z/7z.exe"

download() { # URL FILE SHA256
    curl -fL --retry 3 --retry-delay 10 -o "$2" "$1"
    local actual
    actual="$(sha256_of "$2")"
    if [ "$actual" != "$3" ]; then
        echo "ERROR: sha256 of $(basename "$2") is $actual, expected $3 ($(size_of "$2") bytes)" >&2
        exit 1
    fi
}

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if [ ! -f "$QMAKE" ]; then
    echo "Fetching qmake $QT_VERSION (qtbase for MSVC 2019 x64)"
    download "$QT_URL" "$TMP/qtbase.7z" "$QT_SHA256"
    # The whole package is unpacked (230 MB) and two of its paths are kept.
    (cd "$TMP" && "$SEVENZIP" x -y qtbase.7z > /dev/null)
    rm -rf "$QT"
    mkdir -p "$QT/bin"
    mv "$TMP/$QT_VERSION/msvc2019_64/bin/qmake.exe" "$QMAKE"
    mv "$TMP/$QT_VERSION/msvc2019_64/mkspecs" "$QT/mkspecs"
    # What the Qt installer does after unpacking. Without qt.conf qmake looks for
    # its mkspecs in the folder Qt was built in; with the edition of the package
    # it would ask for a licence.
    printf '[Paths]\nPrefix=..\n' > "$QT/bin/qt.conf"
    sed -i 's/^QT_EDITION = .*/QT_EDITION = OpenSource/; s/^QT_LICHECK = .*/QT_LICHECK =/' "$QT/mkspecs/qconfig.pri"
fi

if [ ! -f "$JOM" ]; then
    echo "Fetching jom 1.1.7"
    download "$JOM_URL" "$TMP/jom.zip" "$JOM_SHA256"
    mkdir -p "$(dirname "$JOM")"
    unzip -q -o "$TMP/jom.zip" jom.exe -d "$(dirname "$JOM")"
fi

ACTUAL="$(sha256_of "$QMAKE")"
if [ "$ACTUAL" != "$QMAKE_SHA256" ]; then
    echo "ERROR: sha256 of qmake.exe is $ACTUAL, expected $QMAKE_SHA256" >&2
    exit 1
fi
# qmake has to run here and to find the mkspecs that were unpacked with it.
"$QMAKE" -v
DATA="$("$QMAKE" -query QT_HOST_DATA | tr -d '\r')"
if [ ! -f "$DATA/mkspecs/win32-msvc/qmake.conf" ]; then
    echo "ERROR: qmake looks for its mkspecs in $DATA/mkspecs, and they are in $QT/mkspecs" >&2
    exit 1
fi
grep -E '^QT_(EDITION|LICHECK) ' "$QT/mkspecs/qconfig.pri" | tr -d '\r'
echo "qmake: $QMAKE, sha256 $ACTUAL, mkspecs in $DATA/mkspecs"
echo "jom: $("$JOM" //VERSION | tr -d '\r'), sha256 $(sha256_of "$JOM")"
echo "qtbase package of Qt $QT_VERSION for MSVC 2019 x64" > "$WORK/qmake-source.txt"

if [ "$PLATFORM" = "win_arm64" ]; then
    QT_ARM64="$WORK/qt/$QT_VERSION/msvc2019_arm64"
    rm -rf "$QT_ARM64"
    cp -a "$QT" "$QT_ARM64"
    if [ ! -f "$QT_ARM64/mkspecs/win32-arm64-msvc2017/qmake.conf" ]; then
        echo "ERROR: the mkspecs of qmake have no win32-arm64-msvc2017" >&2
        exit 1
    fi
    DATA="$("$QT_ARM64/bin/qmake.exe" -query QT_HOST_DATA | tr -d '\r')"
    echo "qmake for arm64: $QT_ARM64/bin/qmake.exe, sha256 $(sha256_of "$QT_ARM64/bin/qmake.exe"), mkspecs in $DATA/mkspecs, spec win32-arm64-msvc2017"
    echo "qtbase package of Qt $QT_VERSION for MSVC 2019 x64; spec win32-arm64-msvc2017" > "$WORK/qmake-source.txt"
fi
