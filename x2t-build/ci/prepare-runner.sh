#!/usr/bin/env bash
# Prepares a GitHub-hosted Ubuntu runner for the x2t build: reports CPU, memory and
# disks, frees space, picks the disk with more room for the work folder and installs
# the packages the build needs from the host.
# Usage: prepare-runner.sh LOG_DIR      (writes WORK=... to $GITHUB_ENV)
# Environment:
#   X2T_FREE_DISK=0   do not remove the preinstalled SDKs: the short route writes 4 GB
set -euo pipefail
LOG_DIR="$1"
mkdir -p "$LOG_DIR"

echo "::group::Runner"
uname -a
. /etc/os-release && echo "$PRETTY_NAME, image ${ImageOS:-?} ${ImageVersion:-?}"
echo "CPU: $(nproc) x $(awk -F: '/model name/{print $2; exit}' /proc/cpuinfo)"
free -m
df -h / /mnt 2>/dev/null || df -h /
echo "::endgroup::"

free_gb() { df -BG --output=avail "$1" 2>/dev/null | tail -1 | tr -dc '0-9'; }
ROOT_BEFORE="$(free_gb /)"
MNT_BEFORE="$(free_gb /mnt || true)"

echo "::group::Free disk space"
if [ "${X2T_FREE_DISK:-1}" != "0" ]; then
    # Preinstalled SDKs this build does not use.
    sudo rm -rf /usr/share/dotnet /usr/local/lib/android /opt/ghc /usr/local/.ghcup \
                /opt/hostedtoolcache/CodeQL /usr/share/swift /usr/local/share/boost \
                /usr/local/share/powershell /usr/local/julia* || true
fi
df -h / /mnt 2>/dev/null || df -h /
echo "::endgroup::"

ROOT_AFTER="$(free_gb /)"
MNT_AFTER="$(free_gb /mnt || true)"

# The temporary disk of the runner, when it is a disk of its own with more room.
WORK="$HOME/x2t-work"
if mountpoint -q /mnt && [ "${MNT_AFTER:-0}" -gt "$ROOT_AFTER" ]; then
    sudo mkdir -p /mnt/x2t-work
    sudo chown "$(id -u):$(id -g)" /mnt/x2t-work
    WORK=/mnt/x2t-work
fi
mkdir -p "$WORK"
echo "WORK=$WORK" >> "$GITHUB_ENV"
echo "Work folder: $WORK"

{
    echo "- Free disk on /: ${ROOT_BEFORE} GB at the start, ${ROOT_AFTER} GB after removing preinstalled SDKs (X2T_FREE_DISK=${X2T_FREE_DISK:-1})"
    echo "- Free disk on /mnt: ${MNT_BEFORE:-none} GB at the start, ${MNT_AFTER:-none} GB after"
    echo "- Work folder: $WORK"
} >> "$LOG_DIR/facts.md"

echo "::group::Packages"
sudo apt-get update -qq
# From build_tools/tools/linux/deps.py, without what only the desktop and server modules need.
# qt5-qmake, qtbase5-dev-tools and debootstrap are for the replacements in fetch-sources.sh;
# binutils-aarch64-linux-gnu is the objcopy of use-official-libs.sh and identity.sh for arm64.
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq \
    build-essential git curl perl p7zip-full zstd autoconf libtool pkg-config \
    libglib2.0-dev python3-pip zip unzip binutils-aarch64-linux-gnu \
    qt5-qmake qtbase5-dev-tools debootstrap
echo "::endgroup::"
