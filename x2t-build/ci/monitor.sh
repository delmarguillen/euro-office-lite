#!/usr/bin/env bash
# Samples memory and disk use every 15 seconds into a CSV, until killed.
# Columns: epoch, memory used MB, swap used MB, used KB on /, used KB on the work folder's disk.
# Usage: monitor.sh FILE WORK_DIR
FILE="$1"
WORK_DIR="$2"
while true; do
    MEM="$(awk '/^MemTotal/{t=$2} /^MemAvailable/{a=$2} /^SwapTotal/{st=$2} /^SwapFree/{sf=$2}
                END{printf "%d,%d", (t-a)/1024, (st-sf)/1024}' /proc/meminfo)"
    ROOT="$(df -k --output=used / | tail -1 | tr -d ' ')"
    WORK="$(df -k --output=used "$WORK_DIR" 2>/dev/null | tail -1 | tr -d ' ')"
    echo "$(date +%s),$MEM,$ROOT,${WORK:-0}" >> "$FILE"
    sleep 15
done
