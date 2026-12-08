#!/usr/bin/env bash
# Puts on a Windows host the two tools build_tools needs besides Visual Studio:
#   - qmake and its mkspecs, where build_x2t.py tells build_tools that Qt is.
#     build_tools only needs qmake from Qt: the core projects use no Qt library.
#     They come from the qtbase packages of the repository of the Qt online
#     installer, and are set up as that installer does.
#   - jom, the make that build_tools runs the makefiles with. build_tools downloads
#     the newest one when its folder does not exist; here it is version 1.1.7.
# Everything is downloaded once and checked by its sha256.
# Which Qt is the one of the official x2t.exe:
#   - win_64: Qt 5.15.2 for MSVC 2019 x64 (msvc2019_64).
#   - win_arm64: Qt 6.5.3 for MSVC 2019 ARM64 (msvc2019_arm64), whose Qt6Core.dll
#     is the one of the Desktop Editors for arm64. That package holds no qmake:
#     its bin/qmake.bat runs the qmake of Qt 6.5.3 for MSVC 2019 x64 on the host,
#     with bin/target_qt.conf, which names the spec win32-arm64-msvc. Qt 6 also
#     changes the compiler flags (C++17, -permissive-), and the version resource
#     qmake writes has three more strings.
# Usage: fetch-tools.sh WORK [PLATFORM]     (PLATFORM: win_64, default, or win_arm64)
set -euo pipefail

WORK="$(cd "$1" && pwd)"
PLATFORM="${2:-win_64}"
. "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

JOM_URL="https://download.qt.io/official_releases/jom/jom_1_1_7.zip"
JOM_SHA256="4c8af345586a9a08fbfd2f613fcac748226d91a75627aa3581b297dd513046fe"
QT_REPOSITORY="https://download.qt.io/online/qtsdkrepository/windows_x86/desktop"
case "$PLATFORM" in
    win_64)
        QT_VERSION="5.15.2"
        QT_URL="$QT_REPOSITORY/qt5_5152/qt.qt5.5152.win64_msvc2019_64/5.15.2-0-202011130602qtbase-Windows-Windows_10-MSVC2019-Windows-Windows_10-X86_64.7z"
        QT_SHA256="e563de40230295841c2eece26e347de709edc4bf035515cc239cae3c994c9af6"
        QMAKE_NAME="qmake.exe"
        QMAKE_SHA256="e873ad3a689a0628c3037a6440221dcd2e426395edf14ffa6379612dede26d36"
        HOST_FILES="qmake.exe"
        ;;
    win_arm64)
        QT_VERSION="6.5.3"
        QT_URL="$QT_REPOSITORY/qt6_653/qt.qt6.653.win64_msvc2019_64/6.5.3-0-202309260341qtbase-Windows-Windows_10_22H2-MSVC2019-Windows-Windows_10_22H2-X86_64.7z"
        QT_SHA256="f2b9a947ffb4f4d0515ca2fa39915161d8431b35e0dd2f04605ce952c2309b54"
        QMAKE_NAME="qmake6.exe"
        QMAKE_SHA256="e4111526091ca7afddcf7766dba0d0e26b6c725895c133c31cfdc4d4d802cae0"
        # The qmake of Qt 6 is linked against Qt6Core.dll.
        HOST_FILES="qmake6.exe qmake.exe Qt6Core.dll"
        QT_ARM64_URL="$QT_REPOSITORY/qt6_653/qt.qt6.653.win64_msvc2019_arm64/6.5.3-0-202309260341qtbase-Windows-Windows_10_22H2-MSVC2019-Windows-Windows_10_22H2-ARM64.7z"
        QT_ARM64_SHA256="2baa6799b6918c8f7cb53ee685a62a0a040c5a0737b6b6925c33d3cae6cb8202"
        ;;
    *)
        echo "ERROR: PLATFORM is $PLATFORM; expected win_64 or win_arm64" >&2
        exit 1
        ;;
esac

# build_tools reads the Qt version from the name of this folder, and looks for
# the compiler folder (msvc2019_64, msvc2019_arm64) inside it.
QT="$WORK/qt/$QT_VERSION/msvc2019_64"
QMAKE="$QT/bin/$QMAKE_NAME"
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

# What the Qt installer does after unpacking a package: a qt.conf, so that qmake
# finds the mkspecs next to it and not in the folder Qt was built in, and the
# open source edition, so that it asks for no licence.
open_source() { # MKSPECS
    sed -i 's/^QT_EDITION = .*/QT_EDITION = OpenSource/; s/^QT_LICHECK = .*/QT_LICHECK =/' "$1/qconfig.pri"
}

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if [ ! -f "$QMAKE" ]; then
    echo "Fetching qmake $QT_VERSION (qtbase for MSVC 2019 x64)"
    download "$QT_URL" "$TMP/qtbase.7z" "$QT_SHA256"
    # The whole package is unpacked and only qmake and the mkspecs are kept.
    (cd "$TMP" && "$SEVENZIP" x -y qtbase.7z > /dev/null)
    rm -rf "$QT"
    mkdir -p "$QT/bin"
    for name in $HOST_FILES; do
        mv "$TMP/$QT_VERSION/msvc2019_64/bin/$name" "$QT/bin/$name"
    done
    mv "$TMP/$QT_VERSION/msvc2019_64/mkspecs" "$QT/mkspecs"
    printf '[Paths]\nPrefix=..\n' > "$QT/bin/qt.conf"
    open_source "$QT/mkspecs"
    rm -rf "$TMP/$QT_VERSION"
fi

if [ ! -f "$JOM" ]; then
    echo "Fetching jom 1.1.7"
    download "$JOM_URL" "$TMP/jom.zip" "$JOM_SHA256"
    mkdir -p "$(dirname "$JOM")"
    unzip -q -o "$TMP/jom.zip" jom.exe -d "$(dirname "$JOM")"
fi

ACTUAL="$(sha256_of "$QMAKE")"
if [ "$ACTUAL" != "$QMAKE_SHA256" ]; then
    echo "ERROR: sha256 of $QMAKE_NAME is $ACTUAL, expected $QMAKE_SHA256" >&2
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
    if [ ! -f "$QT_ARM64/bin/target_qt.conf" ]; then
        echo "Fetching the mkspecs of Qt $QT_VERSION for MSVC 2019 ARM64"
        download "$QT_ARM64_URL" "$TMP/qtbase-arm64.7z" "$QT_ARM64_SHA256"
        (cd "$TMP" && "$SEVENZIP" x -y qtbase-arm64.7z > /dev/null)
        rm -rf "$QT_ARM64"
        mkdir -p "$QT_ARM64/bin"
        mv "$TMP/$QT_VERSION/msvc2019_arm64/bin/target_qt.conf" "$QT_ARM64/bin/target_qt.conf"
        mv "$TMP/$QT_VERSION/msvc2019_arm64/mkspecs" "$QT_ARM64/mkspecs"
        open_source "$QT_ARM64/mkspecs"
        # What the installer writes for a package that is cross-compiled: qmake.bat
        # runs the qmake of the host, and target_qt.conf takes the host files from
        # msvc2019_64 and the mkspecs from this folder.
        printf '@echo off\r\n"%s" -qtconf "%%~dp0\\target_qt.conf" %%*\r\n' \
            "$(cygpath -w "$QT/bin/qmake6.exe")" > "$QT_ARM64/bin/qmake.bat"
        sed -i 's|^HostPrefix=\.\./\.\./*\r*$|HostPrefix=../../msvc2019_64\r|; s|^HostData=target\r*$|HostData=../msvc2019_arm64\r|' \
            "$QT_ARM64/bin/target_qt.conf"
    fi
    query() { cmd //c "$(cygpath -w "$QT_ARM64/bin/qmake.bat")" -query "$1" | tr -d '\r'; }
    XSPEC="$(query QMAKE_XSPEC)"
    DATA="$(query QT_HOST_DATA)"
    VERSION="$(query QT_VERSION)"
    echo "qmake for arm64: $QT_ARM64/bin/qmake.bat, Qt $VERSION, spec $XSPEC, mkspecs in $DATA/mkspecs"
    if [ "$XSPEC" != "win32-arm64-msvc" ] || [ "$VERSION" != "$QT_VERSION" ] \
        || [ ! -f "$DATA/mkspecs/win32-arm64-msvc/qmake.conf" ] \
        || ! grep -q 'QT_ARCH = arm64' "$DATA/mkspecs/qconfig.pri"; then
        echo "ERROR: qmake.bat for arm64 does not give Qt $QT_VERSION, the spec win32-arm64-msvc and the mkspecs of $QT_ARM64" >&2
        tr -d '\r' < "$QT_ARM64/bin/target_qt.conf" >&2
        exit 1
    fi
    echo "qtbase packages of Qt $QT_VERSION for MSVC 2019 x64 (qmake) and ARM64 (mkspecs); spec $XSPEC" > "$WORK/qmake-source.txt"
fi
