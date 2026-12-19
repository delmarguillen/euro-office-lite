#!/bin/bash
# mac/install-tools.sh: installs what run.sh and upgrade.sh need on a macOS
# runner: bash 4 or later and pdftotext.
# Homebrew has no packages for Intel since September 2026: there it compiles
# poppler from source, which takes longer than the job may run. On Intel the
# packages of conda-forge are used instead.
set -euo pipefail

# The standalone file was replaced under the same tag. The archive still
# contains the original executable. Verify both before running it.
MICROMAMBA_URL=https://github.com/mamba-org/micromamba-releases/releases/download/2.10.0-0/micromamba-osx-64.tar.bz2
MICROMAMBA_ARCHIVE_SHA256=17b20c4271d65c030a5c86788f5ca86eb575187209f626edabdb8c6a875c6838
MICROMAMBA_SHA256=8421462a1ef1df9f7acd114f9e2a24c1332ce4f4e29f44465b4acb44e2755172
TOOLS=${RUNNER_TEMP:-/tmp}/harness-tools
BIN=/usr/local/bin

install_with_homebrew() {
  HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install bash poppler
}

# A tool that is already there stays.
link_tool() {
  [ -e "$BIN/$1" ] || ln -s "$TOOLS/env/bin/$1" "$BIN/$1"
}

install_from_conda_forge() {
  mkdir -p "$TOOLS"
  curl -fsSL --retry 3 "$MICROMAMBA_URL" -o "$TOOLS/micromamba.tar.bz2"
  echo "$MICROMAMBA_ARCHIVE_SHA256  $TOOLS/micromamba.tar.bz2" | shasum -a 256 -c -
  tar -xOjf "$TOOLS/micromamba.tar.bz2" bin/micromamba > "$TOOLS/micromamba"
  echo "$MICROMAMBA_SHA256  $TOOLS/micromamba" | shasum -a 256 -c -
  chmod +x "$TOOLS/micromamba"
  "$TOOLS/micromamba" create -y -q -r "$TOOLS/root" -p "$TOOLS/env" \
    --override-channels -c conda-forge bash=5 poppler=26
  # Only these tools: the rest of the environment would hide tools of the system.
  # run.sh and upgrade.sh look for bash in this folder.
  link_tool bash
  link_tool pdftotext
  if [ "${HARNESS_JOURNEYS:-}" = 1 ]; then
    link_tool pdffonts
    link_tool pdftoppm
  fi
}

case $(uname -m) in
  x86_64) install_from_conda_forge ;;
  *) install_with_homebrew ;;
esac

"$(command -v bash)" --version | head -1
pdftotext -v 2>&1 | head -1
if [ "${HARNESS_JOURNEYS:-}" = 1 ]; then
  pdffonts -v
  pdftoppm -v
fi
