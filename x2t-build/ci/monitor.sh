#!/usr/bin/env bash
# Samples memory and disk use every 15 seconds into a CSV, until killed or until
# the file FILE.stop appears (Git Bash has no pkill).
# Columns: epoch, memory used MB, swap used MB, used KB on /, used KB on the work folder's disk.
# Usage: monitor.sh FILE WORK_DIR
FILE="$1"
WORK_DIR="$2"

if [ "$(uname -s)" = "Darwin" ]; then
    # Memory in use: the pages that are active, wired or held by the compressor.
    memory() {
        local used swap
        used="$(vm_stat | awk '
            /page size of/ {size = $8}
            /^Pages active|^Pages wired down|^Pages occupied by compressor/ {pages += $NF}
            END {printf "%d", pages * size / 1048576}')"
        swap="$(sysctl -n vm.swapusage | awk '{printf "%d", $6}')"
        echo "$used,$swap"
    }
    # The volumes of an APFS disk share its space: what is used is what is not free.
    disk_used() { df -k "$1" 2>/dev/null | awk 'NR == 2 {print $2 - $4}'; }
elif [ "$(uname -s)" = "Linux" ]; then
    memory() {
        awk '/^MemTotal/{t=$2} /^MemAvailable/{a=$2} /^SwapTotal/{st=$2} /^SwapFree/{sf=$2}
             END{printf "%d,%d", (t-a)/1024, (st-sf)/1024}' /proc/meminfo
    }
    disk_used() { df -k --output=used "$1" 2>/dev/null | tail -1 | tr -d ' '; }
else
    # Windows under Git Bash: its /proc/meminfo has no MemAvailable, and the swap
    # it names is the page file.
    memory() {
        awk '/^MemTotal/{t=$2} /^MemFree/{f=$2} /^SwapTotal/{st=$2} /^SwapFree/{sf=$2}
             END{printf "%d,%d", (t-f)/1024, (st-sf)/1024}' /proc/meminfo
    }
    disk_used() { df -k --output=used "$1" 2>/dev/null | tail -1 | tr -d ' '; }
fi

while [ ! -e "$FILE.stop" ]; do
    ROOT="$(disk_used /)"
    WORK="$(disk_used "$WORK_DIR")"
    echo "$(date +%s),$(memory),$ROOT,${WORK:-0}" >> "$FILE"
    sleep 15
done
