#!/usr/bin/env bash
# Collects what build_x2t.py built into a folder laid out like the zip that
# scripts/get-x2t-ci.sh downloads: x2t, the libraries it loads and the ICU data.
# DoctRenderer.config and package.config are not built: they are copied from the
# official zip when its unpacked folder is given.
# Usage: package.sh WORK OUT_DIR [OFFICIAL_DIR]
set -euo pipefail

WORK="$(cd "$1" && pwd)"
OUT="$2"
OFFICIAL="${3:-}"
CORE="$WORK/core"
PLATFORM="linux_64"

# The libraries x2t loads (ADD_DEPENDENCY in X2tConverter.pri).
LIBS="graphics kernel UnicodeConverter kernel_network Fb2File PdfFile HtmlFile2 EpubFile XpsFile OFDFile DjVuFile doctrenderer DocxRenderer IWorkFile HWPFile StarMathConverter ooxmlsignature"

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$CORE/build/bin/$PLATFORM/x2t" "$OUT/x2t"
chmod +x "$OUT/x2t"
for lib in $LIBS; do
    cp "$CORE/build/lib/$PLATFORM/lib$lib.so" "$OUT/"
done
cp "$CORE"/Common/3dParty/icu/$PLATFORM/build/libicu*.so.* "$OUT/"
cp "$CORE"/Common/3dParty/v8_89/v8/out.gn/$PLATFORM/icudt*.dat "$OUT/"
if [ -n "$OFFICIAL" ]; then
    cp "$OFFICIAL/DoctRenderer.config" "$OFFICIAL/package.config" "$OUT/"
fi

LDD_OUT="$(LD_LIBRARY_PATH="$OUT" ldd "$OUT/x2t")"
if echo "$LDD_OUT" | grep -q "not found"; then
    echo "ERROR: unresolved shared libraries:" >&2
    echo "$LDD_OUT" | grep "not found" >&2
    exit 1
fi
ls -la "$OUT"
echo "Packaged $(find "$OUT" -type f | wc -l) files, $(du -sh "$OUT" | cut -f1)"
