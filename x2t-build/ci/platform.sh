#!/usr/bin/env bash
# Writes to $GITHUB_ENV what depends on the platform: the short name of the
# architecture, the official zip with its sha256 and the name of our zip.
# The sha256 are the ones scripts/get-x2t-ci.sh pins.
# Usage: platform.sh PLATFORM
set -euo pipefail
case "$1" in
    linux_64)
        ARCH="x64"
        SHA256="5443749c7ce3df9353551570976f3487479d0ca5bb43e05553837d24e9d4e077" ;;
    linux_arm64)
        ARCH="arm64"
        SHA256="c4c32397d9b17bb4c5266fd093649d884fcaa361e1f22294c2d8158aac3550c8" ;;
    *)
        echo "ERROR: unknown platform $1 (linux_64 or linux_arm64)" >&2
        exit 1 ;;
esac
{
    echo "X2T_PLATFORM=$1"
    echo "ARCH=$ARCH"
    echo "OFFICIAL_ZIP=x2t-binaries-linux-$ARCH-10.0.0.169.zip"
    echo "OFFICIAL_ZIP_SHA256=$SHA256"
    echo "OWN_ZIP=x2t-binaries-linux-$ARCH-10.0.0.169-own.zip"
} >> "$GITHUB_ENV"
