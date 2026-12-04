#!/usr/bin/env bash
# Looks the x2t that was just built up in known-results.txt, by platform and tree of core.
# Exit code 1 when the file has another sha256 for them; 0 when it is the same or the
# tree is new, in which case it prints the line to add. The last line it prints
# starts with KNOWN, NEW or DIFFERENT.
# Usage: check-known.sh WORK [PLATFORM]
set -euo pipefail

WORK="$(cd "$1" && pwd)"
PLATFORM="${2:-linux_64}"
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/lib.sh"

X2T="$WORK/core/build/bin/$PLATFORM/x2t"
[ "${PLATFORM%%_*}" != "win" ] || X2T="$X2T.exe"
TREE="$(git -C "$WORK/core" rev-parse 'HEAD^{tree}')"
ACTUAL="$(sha256_of "$X2T")"
EXPECTED="$(awk -v p="$PLATFORM" -v t="$TREE" '$1 == p && $2 == t {print $3}' "$HERE/known-results.txt")"

echo "x2t of $PLATFORM for tree $TREE: sha256 $ACTUAL"
if [ -z "$EXPECTED" ]; then
    echo "Line for known-results.txt:"
    echo "$PLATFORM  $TREE  $ACTUAL"
    echo "NEW: no known result for this tree; add the line above to known-results.txt"
    exit 0
fi
if [ "$ACTUAL" != "$EXPECTED" ]; then
    echo "DIFFERENT: known-results.txt has $EXPECTED"
    exit 1
fi
echo "KNOWN: the same as in known-results.txt"
