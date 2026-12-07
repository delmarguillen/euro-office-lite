#!/usr/bin/env bash
# Prints, as Markdown, the time of each stage and the peaks the monitor saw.
# Usage: summary.sh JOB LOG_DIR
JOB="$1"; LOG_DIR="$2"
echo "### $JOB"
echo
if [ "$(uname -s)" = "Darwin" ]; then
    echo "- Runner: $(sysctl -n hw.ncpu) CPU ($(sysctl -n machdep.cpu.brand_string)), $(sysctl -n hw.memsize | awk '{printf "%.1f GB RAM", $1/1073741824}'), macOS $(sw_vers -productVersion) $(uname -m), image ${ImageVersion:-?}"
elif [ "$(uname -s)" = "Linux" ]; then
    echo "- Runner: $(nproc) CPU, $(awk '/^MemTotal/{printf "%.1f GB RAM", $2/1048576} /^SwapTotal/{printf ", %.1f GB swap", $2/1048576}' /proc/meminfo), $(. /etc/os-release && echo "$PRETTY_NAME"), image ${ImageVersion:-?}"
else
    # Windows under Git Bash; what /proc/meminfo calls swap is the page file.
    echo "- Runner: $(nproc) CPU ($(awk -F': ' '/model name/{print $2; exit}' /proc/cpuinfo)), $(awk '/^MemTotal/{printf "%.1f GB RAM", $2/1048576} /^SwapTotal/{printf ", %.1f GB page file", $2/1048576}' /proc/meminfo), $(cmd //c ver | tr -d '\r' | grep -m1 .), image ${ImageOS:-?} ${ImageVersion:-?}"
fi
if [ -f "$LOG_DIR/stages.csv" ]; then
    echo
    echo "| stage | time | exit |"
    echo "|---|---|---|"
    awk -F, '{printf "| %s | %d min %02d s | %s |\n", $1, $2/60, $2%60, $3; total+=$2}
             END{printf "| **total of the stages** | %d min %02d s | |\n", total/60, total%60}' "$LOG_DIR/stages.csv"
fi
if [ -f "$LOG_DIR/monitor.csv" ]; then
    echo
    awk -F, 'NR==1{m0=$2; r0=$4; w0=$5; t0=$1}
             {if($2>m)m=$2; if($3>s)s=$3; if($4>r)r=$4; if($5>w)w=$5; t1=$1}
             END{printf "- Memory used: %d MB at the start, peak %d MB (swap peak %d MB)\n", m0, m, s;
                 printf "- Disk used on /: %.1f GB at the start, peak %.1f GB (+%.1f GB)\n", r0/1048576, r/1048576, (r-r0)/1048576;
                 printf "- Disk used on the work disk: %.1f GB at the start, peak %.1f GB (+%.1f GB)\n", w0/1048576, w/1048576, (w-w0)/1048576;
                 printf "- Monitored for %d min\n", (t1-t0)/60}' "$LOG_DIR/monitor.csv"
fi
if [ -f "$LOG_DIR/facts.md" ]; then
    echo
    cat "$LOG_DIR/facts.md"
fi
echo
