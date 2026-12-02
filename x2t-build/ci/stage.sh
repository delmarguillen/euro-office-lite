#!/usr/bin/env bash
# Runs a command, keeps its output in LOG_DIR/NAME.log and adds its time to LOG_DIR/stages.csv.
# The console gets a line every minute and, on failure, the end of the log.
# Usage: stage.sh LOG_DIR NAME COMMAND...
set -uo pipefail
LOG_DIR="$1"; NAME="$2"; shift 2
mkdir -p "$LOG_DIR"
LOG="$LOG_DIR/$NAME.log"
START="$(date +%s)"
echo "::group::$NAME"
echo "[$(date '+%H:%M:%S')] $NAME: $*"
"$@" > "$LOG" 2>&1 &
PID=$!
TICK=0
while kill -0 "$PID" 2>/dev/null; do
    sleep 2
    TICK=$((TICK + 1))
    if [ $((TICK % 30)) -eq 0 ]; then
        echo "[$(date '+%H:%M:%S')] $NAME: $(( ($(date +%s) - START) / 60 )) min, $(wc -l < "$LOG") log lines: $(tail -c 300 "$LOG" | tr -d '\r' | tail -1 | cut -c1-160)"
    fi
done
wait "$PID"
STATUS=$?
SECONDS_TAKEN=$(( $(date +%s) - START ))
echo "$NAME,$SECONDS_TAKEN,$STATUS" >> "$LOG_DIR/stages.csv"
echo "[$(date '+%H:%M:%S')] $NAME: exit $STATUS after ${SECONDS_TAKEN}s"
echo "::endgroup::"
if [ "$STATUS" -ne 0 ]; then
    echo "::error::$NAME failed with exit code $STATUS; the last 150 lines of its log follow"
    tail -150 "$LOG"
fi
exit "$STATUS"
