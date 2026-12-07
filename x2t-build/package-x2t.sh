#!/usr/bin/env bash
# Makes the zip of the short route: the official zip with only its x2t replaced by
# ours. Every other entry keeps its bytes. Our x2t gets the date of the official one
# and no extra fields, so the same x2t always gives the same zip.
# Writes OUT_ZIP and OUT_ZIP.sha256.
# Usage: package-x2t.sh OFFICIAL_ZIP X2T OUT_ZIP
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/lib.sh"

# Git Bash has no zip: on Windows the zip is written by windows/package_x2t.py,
# which does the same with x2t.exe.
if is_windows; then
    exec "$(python_cmd)" "$HERE/windows/package_x2t.py" "$1" "$2" "$3"
fi

OFFICIAL_ZIP="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
X2T="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
mkdir -p "$(dirname "$3")"
OUT_ZIP="$(cd "$(dirname "$3")" && pwd)/$(basename "$3")"
export TZ=UTC

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
mkdir "$TMP/official" "$TMP/own"
unzip -q "$OFFICIAL_ZIP" x2t -d "$TMP/official"
cp "$X2T" "$TMP/own/x2t"
chmod 755 "$TMP/own/x2t"
touch -r "$TMP/official/x2t" "$TMP/own/x2t"

rm -f "$OUT_ZIP"
cp "$OFFICIAL_ZIP" "$OUT_ZIP"
(cd "$TMP/own" && zip -q -X "$OUT_ZIP" x2t)

BEFORE="$(unzip -Z1 "$OFFICIAL_ZIP" | sort)"
AFTER="$(unzip -Z1 "$OUT_ZIP" | sort)"
if [ "$BEFORE" != "$AFTER" ]; then
    echo "ERROR: the entries of $OUT_ZIP are not the ones of the official zip" >&2
    exit 1
fi
# The format of sha256sum, which "sha256sum -c" and "shasum -a 256 -c" read.
echo "$(sha256_of "$OUT_ZIP")  $(basename "$OUT_ZIP")" > "$OUT_ZIP.sha256"
echo "x2t: $(size_of "$X2T") bytes, sha256 $(sha256_of "$X2T")"
echo "zip: $(size_of "$OUT_ZIP") bytes, sha256 $(cut -d' ' -f1 "$OUT_ZIP.sha256")"
