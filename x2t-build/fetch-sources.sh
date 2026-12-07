#!/usr/bin/env bash
# Prepares WORK/build_tools and WORK/core for build_x2t.py:
#   - ONLYOFFICE/build_tools and ONLYOFFICE/core at the tag of the x2t the app ships,
#   - the patches of x2t-build/patches on top of core,
#   - the toolchain of the official Linux builds: the Ubuntu 16.04 sysroot (gcc 5.4),
#     qmake from Qt 5.9.9, CMake 3.30 and the Python that build_tools runs its scripts with.
# Usage: fetch-sources.sh WORK
set -euo pipefail

WORK="$(mkdir -p "$1" && cd "$1" && pwd)"
HERE="$(cd "$(dirname "$0")" && pwd)"

TAG="v10.0.0.169"
CORE_COMMIT="76af764fcb777291098c73728044249b6893af6a"
DATA_URL="https://github.com/ONLYOFFICE-data/build_tools_data/raw/refs/heads/master"
# sha256 of the files that build_tools downloads from ONLYOFFICE-data (Git LFS pointers of 2026-12-02).
SYSROOT_SHA256="d74cfd1b7afb4e25066b04a9a2a6d42e9d95cf76e61bcd1a51cfd30c18b0c872"
QT_SHA256="84181f983a5e76c2f8a63f8bf06d5ce27675f543c45febe014514633a1289f0e"
# The CMake that build_tools installs (tools/linux/cmake.sh). libheif needs CMake below 4, and the
# binary has to carry its own libstdc++: it runs with the libraries of the sysroot.
CMAKE_VERSION="3.30.0"
CMAKE_SHA256="09846a3858583f38189b59177586adf125a08c15f3cddcaf7d7d7081ac86969f"

log() { echo "[$(date '+%H:%M:%S')] $*"; }

download() { # URL FILE [SHA256]
    curl -fL --retry 3 --retry-delay 10 -o "$2" "$1"
    if [ -n "${3:-}" ]; then
        local actual
        actual="$(sha256sum "$2" | cut -d' ' -f1)"
        if [ "$actual" != "$3" ]; then
            echo "ERROR: sha256 of $2 is $actual, expected $3" >&2
            exit 1
        fi
    fi
}

if [ ! -d "$WORK/build_tools/.git" ]; then
    log "Cloning build_tools $TAG"
    git clone -q --depth 1 --branch "$TAG" https://github.com/ONLYOFFICE/build_tools.git "$WORK/build_tools"
fi
log "build_tools: $(git -C "$WORK/build_tools" rev-parse HEAD)"

if [ ! -d "$WORK/core/.git" ]; then
    log "Cloning core $TAG"
    git clone -q --depth 1 --branch "$TAG" https://github.com/ONLYOFFICE/core.git "$WORK/core"
    ACTUAL="$(git -C "$WORK/core" rev-parse HEAD)"
    if [ "$ACTUAL" != "$CORE_COMMIT" ]; then
        echo "ERROR: core $TAG is $ACTUAL, expected $CORE_COMMIT" >&2
        exit 1
    fi
    log "Applying $(ls "$HERE"/patches/*.patch | wc -l) patches"
    git -C "$WORK/core" -c user.name=x2t-build -c user.email=x2t-build@localhost \
        am --keep-cr --whitespace=nowarn "$HERE"/patches/*.patch
fi
log "core: $(git -C "$WORK/core" rev-parse HEAD) ($(git -C "$WORK/core" rev-list --count "$CORE_COMMIT"..HEAD) commits on $TAG)"

LINUX="$WORK/build_tools/tools/linux"

if [ ! -x "$LINUX/python3/bin/python3" ]; then
    log "Fetching the Python of build_tools"
    download "$DATA_URL/python/python3.tar.gz" "$LINUX/python3.tar.gz"
    download "$DATA_URL/python/extract.sh" "$LINUX/extract.sh"
    chmod +x "$LINUX/extract.sh"
    (cd "$LINUX" && ./extract.sh > /dev/null)
    ln -sf python3 "$LINUX/python3/bin/python"
    rm -f "$LINUX/python3.tar.gz" "$LINUX/extract.sh"
fi

if [ ! -x "$WORK/tools/cmake/bin/cmake" ]; then
    log "Fetching CMake $CMAKE_VERSION"
    mkdir -p "$WORK/tools"
    download "https://github.com/Kitware/CMake/releases/download/v$CMAKE_VERSION/cmake-$CMAKE_VERSION-linux-x86_64.tar.gz" "$WORK/tools/cmake.tar.gz" "$CMAKE_SHA256"
    (cd "$WORK/tools" && tar -xzf cmake.tar.gz && rm cmake.tar.gz && mv "cmake-$CMAKE_VERSION-linux-x86_64" cmake)
fi

if [ ! -x "$LINUX/qt_build/Qt-5.9.9/gcc_64/bin/qmake" ]; then
    log "Fetching qmake (Qt 5.9.9)"
    mkdir -p "$LINUX/qt_build/Qt-5.9.9"
    download "$DATA_URL/qt/qt_binary_5.9.9_gcc_64.7z" "$LINUX/qt_build/Qt-5.9.9/qt.7z" "$QT_SHA256"
    (cd "$LINUX/qt_build/Qt-5.9.9" && 7z x -y qt.7z > /dev/null && rm qt.7z)
    # What build_tools' qt_binary_fetch.py does after unpacking.
    echo "Prefix = $LINUX/qt_build/Qt-5.9.9/gcc_64" > "$LINUX/qt_build/Qt-5.9.9/gcc_64/onlyoffice_qt.conf"
fi

if [ ! -x "$LINUX/sysroot/ubuntu16-amd64-sysroot/usr/bin/gcc" ]; then
    log "Fetching the Ubuntu 16.04 sysroot"
    download "$DATA_URL/sysroot/ubuntu16-amd64-sysroot.tar.gz" "$LINUX/sysroot/ubuntu16-amd64-sysroot.tar.gz" "$SYSROOT_SHA256"
    (cd "$LINUX/sysroot" && tar -xzf ubuntu16-amd64-sysroot.tar.gz && rm ubuntu16-amd64-sysroot.tar.gz)
    # What build_tools' sysroot/fetch.py does after unpacking.
    (cd "$LINUX/sysroot" && python3 -c "
import importlib.util, sys
sys.path.append('../../../scripts')
spec = importlib.util.spec_from_file_location('fetch', './fetch.py')
fetch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fetch)
fetch.patch_linker_scripts('ubuntu16-amd64-sysroot', 'amd64')
" > /dev/null)
fi
# build_tools downloads both sysroots unless both folders exist; arm64 is not built here.
mkdir -p "$LINUX/sysroot/ubuntu16-arm64-sysroot"

log "gcc: $("$LINUX/sysroot/ubuntu16-amd64-sysroot/usr/bin/gcc" --version | head -1)"
log "cmake: $("$WORK/tools/cmake/bin/cmake" --version | head -1)"
log "qmake: $("$LINUX/qt_build/Qt-5.9.9/gcc_64/bin/qmake" -v | tail -1)"
log "Sources ready in $WORK"
