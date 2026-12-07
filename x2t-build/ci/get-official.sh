#!/usr/bin/env bash
# Downloads the official x2t zip of the 'dependencies' release of the public
# repository, checks its sha256 and unpacks it into DEST_DIR.
# Reads OFFICIAL_ZIP, OFFICIAL_ZIP_SHA256 (platform.sh) and OFFICIAL_ZIP_REPO.
# Usage: get-official.sh ZIP_DIR DEST_DIR
set -euo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"
ZIP_DIR="$1"
DEST="$2"
mkdir -p "$ZIP_DIR" "$DEST"
curl -fL --retry 3 -o "$ZIP_DIR/$OFFICIAL_ZIP" "https://github.com/$OFFICIAL_ZIP_REPO/releases/download/dependencies/$OFFICIAL_ZIP"
ACTUAL="$(sha256_of "$ZIP_DIR/$OFFICIAL_ZIP")"
if [ "$ACTUAL" != "$OFFICIAL_ZIP_SHA256" ]; then
    echo "ERROR: sha256 of $OFFICIAL_ZIP is $ACTUAL, expected $OFFICIAL_ZIP_SHA256" >&2
    exit 1
fi
unzip -q -o "$ZIP_DIR/$OFFICIAL_ZIP" -d "$DEST"
echo "Official x2t: $OFFICIAL_ZIP, sha256 $ACTUAL, $(find "$DEST" -type f | wc -l | tr -d ' ') files"
