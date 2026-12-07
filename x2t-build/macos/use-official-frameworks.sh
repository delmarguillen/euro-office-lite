#!/usr/bin/env bash
# Puts the frameworks of the official x2t zip where the makefile of x2t looks for
# them (-F core/build/lib/PLATFORM -framework NAME), so that x2t links against them
# and none of them has to be built. use-official-libs.sh calls it for macOS.
# Usage: use-official-frameworks.sh WORK OFFICIAL_DIR PLATFORM
set -euo pipefail

WORK="$(cd "$1" && pwd)"
OFFICIAL="$(cd "$2" && pwd)"
PLATFORM="$3"
CORE="$WORK/core"

case "$PLATFORM" in
    mac_arm64) ARCH="arm64"; MIN_MACOS="11.0" ;;
    mac_64) ARCH="x86_64"; MIN_MACOS="10.11" ;;
    *) echo "ERROR: unknown platform $PLATFORM (mac_64 or mac_arm64)" >&2; exit 1 ;;
esac

# The frameworks x2t loads (ADD_DEPENDENCY in X2tConverter.pri).
LIBS="graphics kernel UnicodeConverter kernel_network Fb2File PdfFile HtmlFile2 EpubFile XpsFile OFDFile DjVuFile doctrenderer DocxRenderer IWorkFile HWPFile StarMathConverter ooxmlsignature"

DEST="$CORE/build/lib/$PLATFORM"
mkdir -p "$DEST"
for lib in $LIBS; do
    binary="$OFFICIAL/$lib.framework/Versions/A/$lib"
    if [ ! -f "$binary" ] || [ ! -L "$OFFICIAL/$lib.framework/$lib" ]; then
        echo "ERROR: $OFFICIAL/$lib.framework is not a complete framework: unpack the zip with unzip, which keeps its symbolic links" >&2
        exit 1
    fi
    if ! lipo -archs "$binary" | grep -qw "$ARCH"; then
        echo "ERROR: $lib.framework is for $(lipo -archs "$binary"), not for $ARCH" >&2
        exit 1
    fi
    rm -rf "$DEST/$lib.framework"
    # -R copies the symbolic links of the framework as links.
    cp -R "$OFFICIAL/$lib.framework" "$DEST/"
done

# icu.pri puts three static ICU libraries on the link line of every project. The
# official ones are not in the zip: ICU is linked into UnicodeConverter.framework,
# and x2t takes no code from it (x2t has no ICU symbol, the framework has them
# all). An archive with one unused function stands for each of the three; if x2t
# needed ICU code after all, the link would stop with undefined symbols.
ICU="$CORE/Common/3dParty/icu/$PLATFORM/build"
mkdir -p "$ICU"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
for name in icudata icui18n icuuc; do
    echo "void x2t_build_no_${name}(void) {}" > "$TMP/$name.c"
    xcrun clang -arch "$ARCH" "-mmacosx-version-min=$MIN_MACOS" -c "$TMP/$name.c" -o "$TMP/$name.o"
    rm -f "$ICU/lib$name.a"
    xcrun ar -rc "$ICU/lib$name.a" "$TMP/$name.o"
    xcrun ranlib "$ICU/lib$name.a"
done
echo "Official frameworks for $PLATFORM: $(echo $LIBS | wc -w | tr -d ' ') in core/build/lib/$PLATFORM; ICU: three empty static libraries in core/Common/3dParty/icu/$PLATFORM/build"
