#!/usr/bin/env bash
# Applies the patches of x2t-build/patches that WORK/core does not have yet, in
# order, up to the one numbered LAST (default: all of them).
# fetch-sources.sh runs it unless X2T_PATCHES=0. The workflow builds core at the
# tag first, for the identity check, and runs it afterwards.
# Usage: apply-patches.sh WORK [LAST]
set -euo pipefail

WORK="$(cd "$1" && pwd)"
LAST="${2:-9999}"
HERE="$(cd "$(dirname "$0")" && pwd)"
CORE_COMMIT="76af764fcb777291098c73728044249b6893af6a"

APPLIED="$(git -C "$WORK/core" rev-list --count "$CORE_COMMIT..HEAD")"
for patch in "$HERE"/patches/*.patch; do
    name="$(basename "$patch")"
    number="$((10#${name:0:4}))"
    [ "$number" -gt "$APPLIED" ] || continue
    [ "$number" -le "$LAST" ] || break
    # core.autocrlf: on Windows git would otherwise write the new files with CRLF.
    git -C "$WORK/core" -c user.name=x2t-build -c user.email=x2t-build@localhost -c core.autocrlf=false \
        am -q --keep-cr --whitespace=nowarn "$patch"
    echo "Applied $name"
done
echo "core: $(git -C "$WORK/core" rev-list --count "$CORE_COMMIT..HEAD") patches on the tag, tree $(git -C "$WORK/core" rev-parse 'HEAD^{tree}')"
