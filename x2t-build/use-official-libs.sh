#!/usr/bin/env bash
# Puts the shared libraries of the official x2t zip where the makefile of x2t
# looks for them, so that x2t links against them and none of them has to be built.
# OFFICIAL_DIR is the unpacked official zip of the same platform.
# Usage: use-official-libs.sh WORK OFFICIAL_DIR [PLATFORM]
set -euo pipefail

WORK="$(cd "$1" && pwd)"
OFFICIAL="$(cd "$2" && pwd)"
PLATFORM="${3:-linux_64}"
CORE="$WORK/core"

# On macOS the libraries are frameworks, and ICU is inside one of them.
if [ "${PLATFORM%%_*}" = "mac" ]; then
    exec "$(dirname "$0")/macos/use-official-frameworks.sh" "$WORK" "$OFFICIAL" "$PLATFORM"
fi

# On Windows x2t.exe links against import libraries, which the zip does not
# have: they are made from its DLLs, with the librarian of the MSVC toolset.
if [ "${PLATFORM%%_*}" = "win" ]; then
    HERE="$(cd "$(dirname "$0")" && pwd)"
    . "$HERE/lib.sh"
    WORK="$(abs_dir "$WORK")"
    OFFICIAL="$(abs_dir "$OFFICIAL")"
    exec "$(python_cmd)" "$HERE/windows/msvc.py" "$WORK" "$(python_cmd)" "$HERE/windows/import_libs.py" \
        "$OFFICIAL" "$WORK/core/build/lib/$PLATFORM" "$WORK/core/Common/3dParty/icu/$PLATFORM/build"
fi

# The libraries x2t loads (ADD_DEPENDENCY in X2tConverter.pri).
LIBS="graphics kernel UnicodeConverter kernel_network Fb2File PdfFile HtmlFile2 EpubFile XpsFile OFDFile DjVuFile doctrenderer DocxRenderer IWorkFile HWPFile StarMathConverter ooxmlsignature"

mkdir -p "$CORE/build/lib/$PLATFORM" "$CORE/Common/3dParty/icu/$PLATFORM/build"
for lib in $LIBS; do
    cp "$OFFICIAL/lib$lib.so" "$CORE/build/lib/$PLATFORM/"
done

# ICU, as it was when the official x2t was linked. The packaging of ONLYOFFICE
# took .comment out of every binary and added .gnu_debuglink to the two of ICU.
# x2t is linked against them and the zip keeps its own, so only the link sees these.
# It matters on arm64: the linker orders its erratum 843419 veneers by a name that
# holds a count of the sections it has read, and ICU is read before x2t's objects.
OBJCOPY="objcopy"
[ "$PLATFORM" != "linux_arm64" ] || OBJCOPY="aarch64-linux-gnu-objcopy"
if ! command -v "$OBJCOPY" > /dev/null; then
    echo "ERROR: $OBJCOPY is not installed (packages binutils, binutils-aarch64-linux-gnu)" >&2
    exit 2
fi
ICU="$CORE/Common/3dParty/icu/$PLATFORM/build"
COMMENT="$(mktemp)"
trap 'rm -f "$COMMENT"' EXIT
printf 'GCC: (Ubuntu) 5.4.0\0' > "$COMMENT"

as_built() {
    # as_built LIBRARY [objcopy options]: copies LIBRARY to $ICU without .gnu_debuglink.
    local lib="$1"
    shift
    "$OBJCOPY" --remove-section .gnu_debuglink "$@" "$lib" "$ICU/$(basename "$lib")"
}

# libicuuc is compiled by GCC, which signs in .comment; libicudata is only data.
as_built "$OFFICIAL"/libicuuc.so.* --add-section ".comment=$COMMENT" --set-section-flags .comment=contents,readonly
as_built "$OFFICIAL"/libicudata.so.*
echo "Official libraries for $PLATFORM: $(echo $LIBS | wc -w) in core/build/lib/$PLATFORM and ICU in core/Common/3dParty/icu/$PLATFORM/build"
