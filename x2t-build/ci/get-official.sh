#!/usr/bin/env bash
# Downloads the official x2t zip of the 'dependencies' release of the public
# repository, checks its sha256 and unpacks it into DEST_DIR.
# Reads OFFICIAL_ZIP, OFFICIAL_ZIP_SHA256 (platform.sh) and OFFICIAL_ZIP_REPO.
# win_arm64 has no zip in the release (no OFFICIAL_ZIP_SHA256). Its zip is made
# from the Desktop Editors zip of ONLYOFFICE (DESKTOP_ZIP_URL, checked against
# DESKTOP_ZIP_SHA256) and the arm64 Visual C++ runtime of the Visual Studio of
# this host (windows/official_zip.py), whose Microsoft signatures are checked.
# A later job of the same run gets that zip as an artifact: when ZIP_DIR
# already has it with its .sha256 file, it is checked against that file and used.
# Usage: get-official.sh ZIP_DIR DEST_DIR
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
. "$HERE/lib.sh"
ZIP_DIR="$1"
DEST="$2"
mkdir -p "$ZIP_DIR" "$DEST"
ZIP="$ZIP_DIR/$OFFICIAL_ZIP"

# Each DLL of the runtime has to carry a valid signature of Microsoft.
check_runtime_signatures() { # DIR
    local name result
    for name in msvcp140.dll vcruntime140.dll vcruntime140_1.dll; do
        [ -f "$1/$name" ] || continue
        result="$(X2T_FILE="$(cygpath -w "$1/$name")" powershell -NoLogo -NoProfile -Command \
            '$s = Get-AuthenticodeSignature -LiteralPath $env:X2T_FILE; "$($s.Status) | $($s.SignerCertificate.Subject)"' | tr -d '\r')"
        echo "$name: signature $result"
        case "$result" in
            "Valid | "*"O=Microsoft Corporation"*) ;;
            *) echo "ERROR: $name does not carry a valid signature of Microsoft" >&2; return 1 ;;
        esac
    done
}

make_from_desktop_zip() {
    local desktop="$ZIP_DIR/$(basename "$DESKTOP_ZIP_URL")" actual
    curl -fL --retry 3 --retry-delay 10 -o "$desktop" "$DESKTOP_ZIP_URL"
    actual="$(sha256_of "$desktop")"
    if [ "$actual" != "$DESKTOP_ZIP_SHA256" ]; then
        echo "ERROR: sha256 of $(basename "$desktop") is $actual, expected $DESKTOP_ZIP_SHA256" >&2
        exit 1
    fi
    echo "Desktop Editors zip: $(basename "$desktop"), $(size_of "$desktop") bytes, sha256 $actual"
    "$(python_cmd)" "$HERE/windows/official_zip.py" "$desktop" auto "$ZIP"
    rm -f "$desktop"
}

if [ -z "$OFFICIAL_ZIP_SHA256" ]; then
    if [ -z "${DESKTOP_ZIP_URL:-}" ]; then
        echo "ERROR: $OFFICIAL_ZIP has no sha256 and no Desktop Editors zip to be made from" >&2
        exit 1
    fi
    if [ -f "$ZIP" ] && [ -f "$ZIP.sha256" ]; then
        echo "Official x2t made earlier in this run: $(cat "$ZIP.sha256")"
        (cd "$ZIP_DIR" && sha256sum -c "$OFFICIAL_ZIP.sha256")
    else
        make_from_desktop_zip
    fi
    unzip -q -o "$ZIP" -d "$DEST"
    check_runtime_signatures "$DEST"
    echo "Official x2t: $OFFICIAL_ZIP, sha256 $(sha256_of "$ZIP"), $(find "$DEST" -type f | wc -l | tr -d ' ') files"
    exit 0
fi

curl -fL --retry 3 -o "$ZIP" "https://github.com/$OFFICIAL_ZIP_REPO/releases/download/dependencies/$OFFICIAL_ZIP"
ACTUAL="$(sha256_of "$ZIP")"
if [ "$ACTUAL" != "$OFFICIAL_ZIP_SHA256" ]; then
    echo "ERROR: sha256 of $OFFICIAL_ZIP is $ACTUAL, expected $OFFICIAL_ZIP_SHA256" >&2
    exit 1
fi
unzip -q -o "$ZIP" -d "$DEST"
echo "Official x2t: $OFFICIAL_ZIP, sha256 $ACTUAL, $(find "$DEST" -type f | wc -l | tr -d ' ') files"
