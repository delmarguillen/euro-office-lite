#!/usr/bin/env bash
# Makes the zip of the short route: the official zip with only its x2t replaced by
# ours. Every other entry keeps its bytes. Our x2t gets the date of the official one
# and no extra fields, so the same x2t always gives the same zip.
# Writes OUT_ZIP and OUT_ZIP.sha256.
# Usage: package-x2t.sh OFFICIAL_ZIP X2T OUT_ZIP
set -euo pipefail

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
(cd "$(dirname "$OUT_ZIP")" && sha256sum "$(basename "$OUT_ZIP")" > "$(basename "$OUT_ZIP").sha256")
echo "x2t: $(stat -c %s "$X2T") bytes, sha256 $(sha256sum "$X2T" | cut -d' ' -f1)"
echo "zip: $(stat -c %s "$OUT_ZIP") bytes, sha256 $(cut -d' ' -f1 "$OUT_ZIP.sha256")"
