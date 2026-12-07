#!/usr/bin/env bash
# Tells whether the x2t that was just built is the official one, byte for byte.
# It only can be when core is at the tag, without patches. The official x2t has no
# .comment section (the one GCC signs its objects in), so ours is compared without it.
# Prints both sha256; exit code 0 when they are the same, 1 when not, 2 without objcopy.
# Usage: identity.sh WORK OFFICIAL_DIR [PLATFORM]
set -euo pipefail

WORK="$(cd "$1" && pwd)"
OFFICIAL="$(cd "$2" && pwd)"
PLATFORM="${3:-linux_64}"
BUILT="$WORK/core/build/bin/$PLATFORM/x2t"

# The objcopy of the host, as recent as the one the official x2t went through: the
# objcopy of the sysroot (binutils 2.26) leaves two bytes of the section headers
# different. For arm64 it is the one of the package binutils-aarch64-linux-gnu.
OBJCOPY="objcopy"
[ "$PLATFORM" != "linux_arm64" ] || OBJCOPY="aarch64-linux-gnu-objcopy"
if ! command -v "$OBJCOPY" > /dev/null; then
    echo "ERROR: $OBJCOPY is not installed (packages binutils, binutils-aarch64-linux-gnu)" >&2
    exit 2
fi
STRIPPED="$(mktemp)"
trap 'rm -f "$STRIPPED"' EXIT
"$OBJCOPY" --remove-section .comment "$BUILT" "$STRIPPED"

OURS="$(sha256sum "$STRIPPED" | cut -d' ' -f1)"
THEIRS="$(sha256sum "$OFFICIAL/x2t" | cut -d' ' -f1)"
echo "x2t built at the tag, as built:         $(stat -c %s "$BUILT") bytes, sha256 $(sha256sum "$BUILT" | cut -d' ' -f1)"
echo "x2t built at the tag, without .comment: $(stat -c %s "$STRIPPED") bytes, sha256 $OURS"
echo "official x2t ($PLATFORM):               $(stat -c %s "$OFFICIAL/x2t") bytes, sha256 $THEIRS"
if [ "$OURS" != "$THEIRS" ]; then
    echo "objcopy: $("$OBJCOPY" --version | head -1)"
    echo "bytes that differ: $(cmp -l "$STRIPPED" "$OFFICIAL/x2t" 2> /dev/null | wc -l), the first ones at: $(cmp -l "$STRIPPED" "$OFFICIAL/x2t" 2> /dev/null | head -5 | awk '{printf "%s ", $1}')"
    echo "DIFFERENT: the build is not the official one"
    exit 1
fi
echo "IDENTICAL: the build is the official one, byte for byte"
