#!/usr/bin/env bash
# Builds the Ubuntu 16.04 sysroot of the official Linux builds from the Ubuntu
# archive, with the amd64 part of the recipe ONLYOFFICE publishes next to its
# ready-made sysroot (ONLYOFFICE-data/build_tools_data, sysroot/generate.sh).
# fetch-sources.sh uses it when that ready-made sysroot cannot be downloaded.
# Needs debootstrap and root (sudo). Usage: make-sysroot.sh DEST_DIR
set -euo pipefail

DEST="$1"
MIRROR="http://archive.ubuntu.com/ubuntu"
SUDO=""
[ "$(id -u)" -eq 0 ] || SUDO="sudo"

command -v debootstrap > /dev/null || $SUDO apt-get install -y -qq debootstrap

$SUDO rm -rf "$DEST"
$SUDO debootstrap --arch=amd64 --variant=minbase xenial "$DEST" "$MIRROR"
$SUDO tee "$DEST/etc/apt/sources.list" > /dev/null << EOT
deb $MIRROR xenial main universe
deb $MIRROR xenial-updates main universe
deb $MIRROR xenial-security main universe
EOT
$SUDO cp /etc/resolv.conf "$DEST/etc/resolv.conf"
$SUDO mount -t proc /proc "$DEST/proc"
trap '$SUDO umount "$DEST/proc" 2> /dev/null || true' EXIT
# The proxy variables, if any, are the ones of the host.
$SUDO chroot "$DEST" /usr/bin/env DEBIAN_FRONTEND=noninteractive \
    http_proxy="${http_proxy:-}" https_proxy="${https_proxy:-}" /bin/bash -e << 'CHROOT_EOF'
apt-get update
apt-get install -y \
    build-essential \
    libxkbcommon-dev libxkbcommon-x11-dev \
    libgtk-3-dev libgdk-pixbuf2.0-dev \
    libpango1.0-dev libcairo2-dev \
    libatk1.0-dev libpulse-dev \
    libglib2.0-dev libgl1-mesa-dev libglu1-mesa-dev \
    libcups2-dev libnotify-dev \
    libx11-dev libxext-dev libxrender-dev \
    libicu-dev libicu55 \
    libcurl4-gnutls-dev
apt-get clean
rm -rf /var/lib/apt/lists/* /var/cache/apt/*
CHROOT_EOF
$SUDO umount "$DEST/proc"
trap - EXIT
# Device nodes are of no use in a sysroot.
$SUDO rm -rf "$DEST/dev"
$SUDO mkdir -p "$DEST/dev"
$SUDO find "$DEST" -name "*.la" -delete
# The build runs as the current user and build_tools rewrites links inside the sysroot.
$SUDO chown -R "$(id -u):$(id -g)" "$DEST"
chmod -R u+rwX "$DEST"
echo "Sysroot ready: $DEST ($(du -sh "$DEST" | cut -f1))"
