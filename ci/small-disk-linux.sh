#!/usr/bin/env bash
# Mounts a tmpfs of SIZE (64m by default) at DIR, owned by the current user:
# the small disk of the real x2t save tests (EO_SMALL_DISK), which they fill.
# Usage: ci/small-disk-linux.sh DIR [SIZE]
set -euo pipefail

DIR=$1
SIZE=${2:-64m}

sudo mkdir -p "$DIR"
sudo mount -t tmpfs -o "size=$SIZE,mode=0755,uid=$(id -u),gid=$(id -g)" eo-small-disk "$DIR"
df -B1 "$DIR"
