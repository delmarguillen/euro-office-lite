#!/usr/bin/env bash
# Writes to $GITHUB_ENV what depends on the platform: the system and the short name
# of the architecture, the official zip with its sha256 and the name of our zip.
# The sha256 are the ones scripts/get-x2t-ci.sh pins.
# win_arm64 has no official zip in the release: ci/get-official.sh makes it from
# the Desktop Editors zip of ONLYOFFICE, which DESKTOP_ZIP_URL and its sha256 name.
# Usage: platform.sh PLATFORM
set -euo pipefail
case "$1" in
    linux_64)
        OS="linux"; ARCH="x64"
        SHA256="5443749c7ce3df9353551570976f3487479d0ca5bb43e05553837d24e9d4e077" ;;
    linux_arm64)
        OS="linux"; ARCH="arm64"
        SHA256="c4c32397d9b17bb4c5266fd093649d884fcaa361e1f22294c2d8158aac3550c8" ;;
    mac_64)
        OS="macos"; ARCH="x64"
        SHA256="d8eef7f83d2a8744d565ffd0c9fe4079749b68c2e1b09563fcd651f2e642bb15" ;;
    mac_arm64)
        OS="macos"; ARCH="arm64"
        SHA256="bd82aa08dec628e5f1b4aad8ff2be3d6938930355023056ad7a920420866e9e8" ;;
    win_64)
        OS="windows"; ARCH="x64"
        SHA256="f7d0a6f1e467d04ffec3c1313acc53a80fca528c7667ad565362672d180cafe4" ;;
    win_arm64)
        OS="windows"; ARCH="arm64"
        SHA256=""
        DESKTOP_ZIP_URL="https://github.com/ONLYOFFICE/DesktopEditors/releases/download/v10.0.0/DesktopEditors_arm64.zip"
        DESKTOP_ZIP_SHA256="02bb5cdf8458bbffac5c7d7c031cbbc98f839874babdb293cfee5aa32ede0e1e" ;;
    *)
        echo "ERROR: unknown platform $1 (linux_64, linux_arm64, mac_64, mac_arm64, win_64 or win_arm64)" >&2
        exit 1 ;;
esac
{
    echo "X2T_PLATFORM=$1"
    echo "ARCH=$ARCH"
    echo "OFFICIAL_ZIP=x2t-binaries-$OS-$ARCH-10.0.0.169.zip"
    echo "OFFICIAL_ZIP_SHA256=$SHA256"
    echo "OWN_ZIP=x2t-binaries-$OS-$ARCH-10.0.0.169-own5.zip"
    echo "DESKTOP_ZIP_URL=${DESKTOP_ZIP_URL:-}"
    echo "DESKTOP_ZIP_SHA256=${DESKTOP_ZIP_SHA256:-}"
} >> "$GITHUB_ENV"

# Since December 2026 Git Bash on the Windows runners has no unzip: the next steps
# find windows/bin/unzip first in PATH, which does what the build needs with Python.
if [ "$OS" = "windows" ] && ! command -v unzip > /dev/null; then
    cygpath -w "$(cd "$(dirname "$0")/../windows/bin" && pwd)" >> "$GITHUB_PATH"
fi
