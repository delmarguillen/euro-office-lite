#!/bin/bash
# install.sh [DIR]: installs into DIR ($HARNESS_VALIDATORS, ~/eol-validators by
# default) what validate.py and the xlsx-model check run, each at a fixed
# version and checked by its sha256:
#   bin/ooxml-validator  OOXML-Validator, from its GitHub release
#   bin/odfvalidator     odfvalidator of the ODF Toolkit, from Maven Central
#   bin/python           python3 with openpyxl (requirements.txt), from PyPI
# Needs bash, curl, python3 with pip, unzip, tar and java 11 or later.
# Linux x64 and arm64 only. Exit status: 0 installed, 1 otherwise.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
DIR=${1:-${HARNESS_VALIDATORS:-$HOME/eol-validators}}

OOXML_REPO=mikeebowen/OOXML-Validator
OOXML_TAG=v2.1.6
ODF_VERSION=0.13.0
ODF_SHA256=5684feec5cbdcd5783998978c096ac9ccea53a454e2d6ae803ce482d2336d1dc
ODF_URL=https://repo1.maven.org/maven2/org/odftoolkit/odfvalidator/$ODF_VERSION/odfvalidator-$ODF_VERSION-jar-with-dependencies.jar

say() { echo "[validators] $*" >&2; }
die() { say "$*"; exit 1; }

# The asset of OOXML_TAG for this machine and its sha256. The release gives no
# digest: these are of the first download, on the GitHub runners of 07/12/2026.
ooxml_asset() {
  case $(uname -m) in
    x86_64) echo 'linux-x64\.zip$ e1dcebba46b937a68831ec194f5a67e7312a300902678254c3b463dcff5cf499' ;;
    aarch64) echo 'linux-arm64\.zip$ 0fc57f2106281dff09839741c4748a5e86b964347ab861cdec29b120c9fc9c11' ;;
    *) die "no OOXML-Validator for $(uname -m)" ;;
  esac
}

need() {
  command -v "$1" >/dev/null || die "needs $1"
}

check_java() {
  local version
  need java
  version=$(java -version 2>&1 | grep -m1 -oE 'version "[0-9]+' | grep -oE '[0-9]+$' || true)
  [ -n "$version" ] || die "cannot read the version of java"
  [ "$version" -ge 11 ] || die "odfvalidator needs java 11 or later, found $version"
}

sha256_of() { sha256sum "$1" | cut -d' ' -f1; }

install_odf() {
  local jar=$DIR/lib/odfvalidator-$ODF_VERSION.jar
  check_java
  if [ ! -f "$jar" ] || [ "$(sha256_of "$jar")" != "$ODF_SHA256" ]; then
    curl -fsSL --retry 3 -o "$jar.part" "$ODF_URL"
    [ "$(sha256_of "$jar.part")" = "$ODF_SHA256" ] || { rm -f "$jar.part"; die "$ODF_URL: wrong sha256"; }
    mv "$jar.part" "$jar"
  fi
  # java prints JAVA_TOOL_OPTIONS on stderr, which is not a finding.
  cat > "$DIR/bin/odfvalidator" <<EOF
#!/bin/sh
exec java -jar "$jar" "\$@" 2>&1 | grep -v '^Picked up '
EOF
  chmod +x "$DIR/bin/odfvalidator"
}

# The file of the release that runs: a single-file CLI, or a .dll for dotnet.
ooxml_entry() {
  local found
  found=$(find "$1" -type f -name 'OOXMLValidatorCLI' -print -quit)
  [ -n "$found" ] && { chmod +x "$found"; echo "exec \"$found\""; return; }
  found=$(find "$1" -type f -name 'OOXMLValidatorCLI.dll' -print -quit)
  [ -n "$found" ] || die "no OOXMLValidatorCLI in the release asset"
  need dotnet
  echo "exec dotnet \"$found\""
}

unpack() {
  local archive=$1 into=$2
  rm -rf "$into"
  mkdir -p "$into"
  case $archive in
    *.zip) unzip -q "$archive" -d "$into" ;;
    *.tar.gz|*.tgz) tar -xzf "$archive" -C "$into" ;;
    *) die "cannot unpack $archive" ;;
  esac
}

install_ooxml() {
  local asset regex sha archive entry
  asset=$(ooxml_asset)
  regex=${asset%% *}
  sha=${asset#* }
  archive=$(python3 "$HERE/../fetch_release.py" "$OOXML_TAG" "$regex" "$DIR/download" \
    --repo "$OOXML_REPO" ${sha:+--sha256 "$sha"}) || die "cannot download OOXML-Validator $OOXML_TAG"
  say "OOXML-Validator $OOXML_TAG: $(basename "$archive") sha256 $(sha256_of "$archive")"
  unpack "$archive" "$DIR/ooxml"
  entry=$(ooxml_entry "$DIR/ooxml")
  printf '#!/bin/sh\n%s "$@"\n' "$entry" > "$DIR/bin/ooxml-validator"
  chmod +x "$DIR/bin/ooxml-validator"
}

install_python() {
  rm -rf "$DIR/python"
  python3 -m pip install --quiet --disable-pip-version-check --no-deps --only-binary :all: \
    --require-hashes --target "$DIR/python" -r "$HERE/requirements.txt"
  cat > "$DIR/bin/python" <<EOF
#!/bin/sh
PYTHONPATH="$DIR/python\${PYTHONPATH:+:\$PYTHONPATH}" exec python3 "\$@"
EOF
  chmod +x "$DIR/bin/python"
}

main() {
  need curl
  need python3
  need unzip
  mkdir -p "$DIR/bin" "$DIR/lib" "$DIR/download"
  install_odf
  install_ooxml
  install_python
  say "odfvalidator: $("$DIR/bin/odfvalidator" -V | head -1)"
  say "openpyxl: $("$DIR/bin/python" -c 'import openpyxl; print(openpyxl.__version__)')"
  say "installed in $DIR"
}

main
