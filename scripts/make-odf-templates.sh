#!/usr/bin/env bash
# Writes src-tauri/templates/blank.odt, blank.ods and blank.odp from the
# OOXML blanks next to them, so a new document starts with the same content in
# either format. x2t converts each one with the name the app gives it, and the
# package is then rewritten with fixed dates so the same x2t gives the same
# bytes.
#
# Run after get-x2t-ci.sh: bash scripts/make-odf-templates.sh [binaries-dir]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TEMPLATES="$ROOT/src-tauri/templates"
BINARIES="$(cd "${1:-$ROOT/src-tauri/binaries}" && pwd)"
X2T="$(find "$BINARIES" -maxdepth 1 -name 'x2t*' -type f | head -n 1)"
[ -n "$X2T" ] || { echo "no x2t in $BINARIES" >&2; exit 1; }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# Format ids of x2t 10: 67 ODT, 259 ODS, 131 ODP.
convert() {
    local from="$1" to="$2" format="$3"
    mkdir -p "$WORK/tmp"
    cat > "$WORK/params.xml" <<PARAMS
<?xml version="1.0" encoding="utf-8"?>
<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema">
<m_sFileFrom>$TEMPLATES/$from</m_sFileFrom>
<m_sFileTo>$WORK/$to</m_sFileTo>
<m_nFormatTo>$format</m_nFormatTo>
<m_sTempDir>$WORK/tmp</m_sTempDir>
<options>
<allowPrivateIP>false</allowPrivateIP>
<allowNetworkRequest>false</allowNetworkRequest>
</options>
</TaskQueueDataConvert>
PARAMS
    (cd "$BINARIES" && APPLICATION_NAME=Euro-Office-Lite LD_LIBRARY_PATH="$BINARIES" "$X2T" "$WORK/params.xml")
    # mimetype first and stored, as ODF requires; every entry dated 1980 like
    # the OOXML blanks.
    python3 -I - "$WORK/$to" "$TEMPLATES/$to" <<'PY'
import sys, zipfile
source, target = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(source) as package:
    names = package.namelist()
    parts = {name: package.read(name) for name in names}
order = ["mimetype"] + [name for name in names if name != "mimetype"]
with zipfile.ZipFile(target, "w") as out:
    for name in order:
        info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_STORED if name == "mimetype" else zipfile.ZIP_DEFLATED
        out.writestr(info, parts[name])
PY
    echo "$to: $(wc -c < "$TEMPLATES/$to") bytes"
}

convert blank.docx blank.odt 67
convert blank.xlsx blank.ods 259
convert blank.pptx blank.odp 131
