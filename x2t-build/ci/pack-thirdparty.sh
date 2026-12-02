#!/usr/bin/env bash
# Packs what the core projects use from core/Common/3dParty after the thirdparty and
# v8 stages: the built libraries, their headers and the sources that core compiles
# itself. Left out: the V8 checkout apart from its static library, its ICU data and
# the headers doctrenderer includes (include/ and src/base/); depot_tools; and the
# source and object trees of boost, ICU and OpenSSL.
# Unpack with: tar --zstd -xf FILE.tar.zst -C WORK/core/Common/3dParty
# Usage: pack-thirdparty.sh WORK FILE.tar.zst
set -euo pipefail
WORK="$(cd "$1" && pwd)"
OUT="$2"
LIST="$(mktemp)"
cd "$WORK/core/Common/3dParty"
V8="./v8_89/v8"
test -f "$V8/out.gn/linux_64/obj/libv8_monolith.a"
{
    find . -mindepth 1 \( -name .git -o -path ./boost/boost_1_72_0 -o -path ./icu/icu \
        -o -path ./openssl/openssl -o -path ./v8_89 \) -prune -o \( -type f -o -type l \) -print
    find "$V8/include" \( -type f -o -type l \) -print
    find "$V8/src/base" -name '*.h' -print
    echo "$V8/out.gn/linux_64/obj/libv8_monolith.a"
    ls "$V8"/out.gn/linux_64/icudt*.dat
} > "$LIST"
tar --zstd -cf "$OUT" -T "$LIST"
rm -f "$LIST"
echo "Packed $(tar --zstd -tf "$OUT" | wc -l) files: $(du -h "$OUT" | cut -f1)"
