#!/usr/bin/env bash
# Prepares WORK/build_tools and WORK/core for build_x2t.py:
#   - ONLYOFFICE/build_tools and ONLYOFFICE/core at the tag of the x2t the app ships,
#   - the patches of x2t-build/patches on top of core (not with X2T_PATCHES=0),
#   - the toolchain of the official Linux builds: the Ubuntu 16.04 sysroot (gcc 5.4),
#     qmake from Qt 5.9.9, CMake 3.30 and the Python that build_tools runs its scripts with.
# PLATFORM is linux_64 (default), linux_arm64, mac_64, mac_arm64, win_64 or win_arm64.
# Linux arm64 is cross-compiled on an x64 host, as build_tools does: the compiler is
# in the amd64 sysroot, the libraries come from the arm64 sysroot and qmake is the
# one of the host.
# macOS is built on a Mac of the same architecture, with its Xcode: there only
# qmake is fetched (macos/fetch-qmake.sh), and the rest of this file is not used.
# Windows is built on Windows x64, under Git Bash, with a Visual Studio of the host:
# there qmake and jom are fetched (windows/fetch-tools.sh). Windows arm64 is
# cross-compiled there, as build_tools does: qmake is the one of the host.
# The sysroots and qmake come from ONLYOFFICE-data/build_tools_data (Git LFS), as in
# build_tools. For linux_64 there is a replacement when one of them cannot be
# downloaded: the sysroot is built with make-sysroot.sh, and qmake is the one of the
# host (packages qt5-qmake and qtbase5-dev-tools). The log says which one was used.
# Usage: fetch-sources.sh WORK [PLATFORM]
# Environment:
#   X2T_PATCHES=0   leave core at the tag; apply-patches.sh adds the patches later
#   X2T_DATA_URL, X2T_LFS_URL   other addresses for the plain and the LFS files of
#                   build_tools_data, for hosts that cannot reach github.com/.../raw
set -euo pipefail

WORK="$(mkdir -p "$1" && cd "$1" && pwd)"
PLATFORM="${2:-linux_64}"
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/lib.sh"

case "$PLATFORM" in
    linux_64 | linux_arm64) HOST="Linux x86_64" ;;
    mac_64) HOST="Darwin x86_64" ;;
    mac_arm64) HOST="Darwin arm64" ;;
    win_64 | win_arm64) HOST="Windows x86_64" ;;
    *) echo "ERROR: unknown platform $PLATFORM (linux_64, linux_arm64, mac_64, mac_arm64, win_64 or win_arm64)" >&2; exit 1 ;;
esac
THIS_HOST="$(uname -sm)"
case "$THIS_HOST" in
    # Git Bash names itself MINGW64_NT-10.0-20348 or alike.
    MINGW* | MSYS*) THIS_HOST="Windows ${THIS_HOST##* }" ;;
esac
if [ "$THIS_HOST" != "$HOST" ]; then
    echo "ERROR: $PLATFORM is built on a $HOST host, and this one is $THIS_HOST" >&2
    exit 1
fi
if [ "${PLATFORM%%_*}" = "win" ]; then
    # Git for Windows turns LF into CRLF in what it checks out unless told not to.
    # The sources are compiled as their repositories have them.
    export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.autocrlf GIT_CONFIG_VALUE_0=false
fi

TAG="v10.0.0.169"
CORE_COMMIT="76af764fcb777291098c73728044249b6893af6a"
# The commit of build_tools at TAG; build_x2t.py has it too. Its scripts run in the build.
BUILD_TOOLS_COMMIT="3d60b4cc5a9c776a35e7c28fb5ddb73b24960725"
GITHUB_DATA_URL="https://github.com/ONLYOFFICE-data/build_tools_data/raw/refs/heads/master"
DATA_URL="${X2T_DATA_URL:-$GITHUB_DATA_URL}"
LFS_URL="${X2T_LFS_URL:-$GITHUB_DATA_URL}"
# sha256 of the files of ONLYOFFICE-data/build_tools_data at 382ce03 (2026-07-20).
SYSROOT_SHA256="d74cfd1b7afb4e25066b04a9a2a6d42e9d95cf76e61bcd1a51cfd30c18b0c872"
SYSROOT_ARM64_SHA256="9fea5d2a1796f3cbe5abd9659e6d54d67a0f205bafa620b38c92d8abe98992a0"
QT_SHA256="84181f983a5e76c2f8a63f8bf06d5ce27675f543c45febe014514633a1289f0e"
QT_ARM64_SHA256="83b1d02b86f2137c230a4e8ecc43d23517dbf67dae5fcf7ecf18ca71e6c2c12d"
PYTHON_SHA256="c251fd88959ad83a64711d37d7897d0bf7a3ed272f23b6ef6216e0eed0bf9360"
PYTHON_EXTRACT_SHA256="1eb764fe6c73fd9d372966c038268c8c374d597613e9d4f341f3059dcec21539"
# The CMake that build_tools installs (tools/linux/cmake.sh). libheif needs CMake below 4, and the
# binary has to carry its own libstdc++: it runs with the libraries of the sysroot.
CMAKE_VERSION="3.30.0"
CMAKE_SHA256="09846a3858583f38189b59177586adf125a08c15f3cddcaf7d7d7081ac86969f"

log() { echo "[$(date '+%H:%M:%S')] $*"; }

# Downloads URL to FILE and checks its sha256. Returns 1, without the file, when either fails.
download() { # URL FILE SHA256
    if ! curl -fL --retry 3 --retry-delay 10 -o "$2" "$1"; then
        log "WARNING: could not download $1"
        rm -f "$2"
        return 1
    fi
    local actual
    actual="$(sha256sum "$2" | cut -d' ' -f1)"
    if [ "$actual" != "$3" ]; then
        log "WARNING: sha256 of $(basename "$2") is $actual, expected $3 ($(stat -c %s "$2") bytes: $(head -c 120 "$2" | tr -c '[:print:]' ' '))"
        rm -f "$2"
        return 1
    fi
}

# What build_tools' sysroot/fetch.py does after unpacking a sysroot.
patch_sysroot() { # ARCH (amd64 or arm64)
    (cd "$LINUX/sysroot" && python3 -c "
import importlib.util, sys
sys.path.append('../../../scripts')
spec = importlib.util.spec_from_file_location('fetch', './fetch.py')
fetch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fetch)
fetch.patch_linker_scripts('ubuntu16-$1-sysroot', '$1')
" > /dev/null)
}

if [ ! -d "$WORK/build_tools/.git" ]; then
    log "Cloning build_tools $TAG"
    git clone -q --depth 1 --branch "$TAG" https://github.com/ONLYOFFICE/build_tools.git "$WORK/build_tools"
fi
# Also a checkout of an earlier run: a tag can be moved, and a file can have been edited.
check_checkout "$WORK/build_tools" "$BUILD_TOOLS_COMMIT" build_tools
log "build_tools: $(git -C "$WORK/build_tools" rev-parse HEAD)"

if [ ! -d "$WORK/core/.git" ]; then
    log "Cloning core $TAG"
    git clone -q --depth 1 --branch "$TAG" https://github.com/ONLYOFFICE/core.git "$WORK/core"
    ACTUAL="$(git -C "$WORK/core" rev-parse HEAD)"
    if [ "$ACTUAL" != "$CORE_COMMIT" ]; then
        echo "ERROR: core $TAG is $ACTUAL, expected $CORE_COMMIT" >&2
        exit 1
    fi
    if [ "${X2T_PATCHES:-1}" != "0" ]; then
        "$HERE/apply-patches.sh" "$WORK"
    fi
fi
log "core: $(git -C "$WORK/core" rev-parse HEAD), tree $(git -C "$WORK/core" rev-parse 'HEAD^{tree}') ($(git -C "$WORK/core" rev-list --count "$CORE_COMMIT"..HEAD) commits on $TAG)"

if [ "${PLATFORM%%_*}" = "mac" ]; then
    "$HERE/macos/fetch-qmake.sh" "$WORK" "$PLATFORM"
    log "Sources ready in $WORK"
    exit 0
fi
if [ "${PLATFORM%%_*}" = "win" ]; then
    "$HERE/windows/fetch-tools.sh" "$WORK" "$PLATFORM"
    log "Sources ready in $WORK"
    exit 0
fi

LINUX="$WORK/build_tools/tools/linux"
QT="$LINUX/qt_build/Qt-5.9.9"
SYSROOT="$LINUX/sysroot/ubuntu16-amd64-sysroot"

if [ ! -x "$LINUX/python3/bin/python3" ]; then
    log "Fetching the Python of build_tools"
    download "$DATA_URL/python/python3.tar.gz" "$LINUX/python3.tar.gz" "$PYTHON_SHA256"
    download "$DATA_URL/python/extract.sh" "$LINUX/extract.sh" "$PYTHON_EXTRACT_SHA256"
    chmod +x "$LINUX/extract.sh"
    (cd "$LINUX" && ./extract.sh > /dev/null)
    # What build_tools' python.sh adds: its scripts call 'python'.
    ln -sf python3 "$LINUX/python3/bin/python"
    rm -f "$LINUX/python3.tar.gz" "$LINUX/extract.sh"
fi

if [ ! -x "$WORK/tools/cmake/bin/cmake" ]; then
    log "Fetching CMake $CMAKE_VERSION"
    mkdir -p "$WORK/tools"
    download "https://github.com/Kitware/CMake/releases/download/v$CMAKE_VERSION/cmake-$CMAKE_VERSION-linux-x86_64.tar.gz" "$WORK/tools/cmake.tar.gz" "$CMAKE_SHA256"
    (cd "$WORK/tools" && tar -xzf cmake.tar.gz && rm cmake.tar.gz && mv "cmake-$CMAKE_VERSION-linux-x86_64" cmake)
fi

if [ ! -x "$QT/gcc_64/bin/qmake" ]; then
    mkdir -p "$QT"
    log "Fetching qmake (Qt 5.9.9 of build_tools)"
    if download "$LFS_URL/qt/qt_binary_5.9.9_gcc_64.7z" "$QT/qt.7z" "$QT_SHA256" \
            && (cd "$QT" && 7z x -y qt.7z > /dev/null && rm qt.7z) \
            && [ -x "$QT/gcc_64/bin/qmake" ] && "$QT/gcc_64/bin/qmake" -v > /dev/null; then
        # What build_tools' qt_binary_fetch.py does after unpacking.
        echo "Prefix = $QT/gcc_64" > "$QT/gcc_64/onlyoffice_qt.conf"
        echo "official Qt 5.9.9 package" > "$WORK/qmake-source.txt"
    else
        log "WARNING: the Qt package of build_tools is not usable; using the qmake of the host"
        ls -la "$QT" || true
        rm -rf "$QT/gcc_64" "$QT/qt.7z"
        HOST_QMAKE_DIR="/usr/lib/x86_64-linux-gnu/qt5/bin"
        if [ ! -x "$HOST_QMAKE_DIR/qmake" ]; then
            echo "ERROR: no qmake in $HOST_QMAKE_DIR; install qt5-qmake and qtbase5-dev-tools" >&2
            exit 1
        fi
        # The layout of build_tools' use_system_qt.py.
        mkdir -p "$QT/gcc_64"
        ln -s "$HOST_QMAKE_DIR" "$QT/gcc_64/bin"
        ln -s /usr/lib/x86_64-linux-gnu "$QT/gcc_64/lib"
        echo "qmake of the host" > "$WORK/qmake-source.txt"
    fi
fi

if [ ! -x "$SYSROOT/usr/bin/gcc" ]; then
    log "Fetching the Ubuntu 16.04 sysroot of build_tools"
    if download "$LFS_URL/sysroot/ubuntu16-amd64-sysroot.tar.gz" "$LINUX/sysroot/ubuntu16-amd64-sysroot.tar.gz" "$SYSROOT_SHA256" \
            && (cd "$LINUX/sysroot" && tar -xzf ubuntu16-amd64-sysroot.tar.gz && rm ubuntu16-amd64-sysroot.tar.gz) \
            && [ -x "$SYSROOT/usr/bin/gcc" ]; then
        echo "official sysroot package" > "$WORK/sysroot-source.txt"
    else
        log "WARNING: the sysroot of build_tools is not usable; building it with make-sysroot.sh"
        rm -rf "$SYSROOT" "$LINUX/sysroot/ubuntu16-amd64-sysroot.tar.gz"
        "$HERE/make-sysroot.sh" "$SYSROOT"
        echo "built with make-sysroot.sh" > "$WORK/sysroot-source.txt"
    fi
    patch_sysroot amd64
fi

ARM64_SYSROOT="$LINUX/sysroot/ubuntu16-arm64-sysroot"
if [ "$PLATFORM" = "linux_arm64" ]; then
    if [ ! -x "$SYSROOT/usr/bin/aarch64-linux-gnu-g++" ]; then
        echo "ERROR: the amd64 sysroot has no aarch64 cross compiler; only the official sysroot package has it" >&2
        exit 1
    fi
    if [ ! -d "$ARM64_SYSROOT/usr/lib/aarch64-linux-gnu" ]; then
        log "Fetching the Ubuntu 16.04 arm64 sysroot of build_tools"
        rm -rf "$ARM64_SYSROOT"
        download "$LFS_URL/sysroot/ubuntu16-arm64-sysroot.tar.gz" "$LINUX/sysroot/ubuntu16-arm64-sysroot.tar.gz" "$SYSROOT_ARM64_SHA256"
        (cd "$LINUX/sysroot" && tar -xzf ubuntu16-arm64-sysroot.tar.gz && rm ubuntu16-arm64-sysroot.tar.gz)
        patch_sysroot arm64
    fi
    if [ ! -x "$QT/gcc_arm64/bin/qmake" ]; then
        if [ ! -f "$QT/gcc_64/onlyoffice_qt.conf" ]; then
            echo "ERROR: linux_arm64 needs the official Qt package, not the qmake of the host" >&2
            exit 1
        fi
        log "Fetching the arm64 Qt 5.9.9 of build_tools"
        rm -rf "$QT/gcc_arm64"
        download "$LFS_URL/qt/qt_binary_5.9.9_gcc_arm64.7z" "$QT/qt_arm64.7z" "$QT_ARM64_SHA256"
        (cd "$QT" && 7z x -y qt_arm64.7z > /dev/null && rm qt_arm64.7z)
        # What build_tools' qt_binary_fetch.py does on an x64 host: the arm64 folder
        # keeps its mkspecs and libraries and gets the qmake that runs here.
        echo "Prefix = $QT/gcc_arm64" > "$QT/gcc_arm64/onlyoffice_qt.conf"
        mv "$QT/gcc_arm64/bin" "$QT/gcc_arm64/_bin"
        cp -a "$QT/gcc_64/bin" "$QT/gcc_arm64/bin"
    fi
    log "cross gcc: $("$SYSROOT/usr/bin/aarch64-linux-gnu-gcc" --version | head -1)"
    log "arm64 qmake: the qmake of gcc_64 in $QT/gcc_arm64"
else
    # build_tools downloads both sysroots unless both folders exist.
    mkdir -p "$ARM64_SYSROOT"
fi

log "gcc: $("$SYSROOT/usr/bin/gcc" --version | head -1) [$(cat "$WORK/sysroot-source.txt" 2> /dev/null || echo "already there")]"
log "qmake: $("$QT/gcc_64/bin/qmake" -v | tail -1) [$(cat "$WORK/qmake-source.txt" 2> /dev/null || echo "already there")]"
log "cmake: $("$WORK/tools/cmake/bin/cmake" --version | head -1)"
log "python: $("$LINUX/python3/bin/python3" --version 2>&1)"
log "Sources ready in $WORK"
