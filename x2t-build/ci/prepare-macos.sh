#!/usr/bin/env bash
# Prepares a GitHub-hosted macOS runner for the x2t build: reports the machine,
# the Xcodes it has and the tools the build uses, and picks the Xcode to build with.
# Usage: prepare-macos.sh LOG_DIR      (writes WORK=... and DEVELOPER_DIR=... to $GITHUB_ENV)
set -euo pipefail
LOG_DIR="$1"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$LOG_DIR"

echo "::group::Runner"
uname -a
sw_vers
echo "Image: ${ImageOS:-?} ${ImageVersion:-?}"
echo "CPU: $(sysctl -n hw.ncpu) x $(sysctl -n machdep.cpu.brand_string)"
echo "Memory: $(sysctl -n hw.memsize | awk '{printf "%.1f GB", $1/1073741824}'); swap: $(sysctl -n vm.swapusage)"
df -h /
# An arm64 Mac runs x86_64 programs only when Rosetta is installed.
echo "Rosetta: $(arch -x86_64 /usr/bin/true 2> /dev/null && echo "runs x86_64 programs" || echo "not available")"
echo "::endgroup::"

echo "::group::Xcode"
ls -d /Applications/Xcode*.app 2> /dev/null || echo "no Xcode in /Applications"
echo "Selected on the host: $(xcode-select --print-path)"
DEVELOPER_DIR="$("$HERE/macos/select-xcode.sh")"
export DEVELOPER_DIR
# The build cannot start with an Xcode whose licence or first launch is pending.
if ! xcrun xcodebuild -license check || ! xcrun clang --version > /dev/null; then
    echo "::warning::$DEVELOPER_DIR is not ready to build; using the Xcode selected on the host"
    DEVELOPER_DIR="$(env -u DEVELOPER_DIR xcode-select --print-path)"
    export DEVELOPER_DIR
fi
xcrun xcodebuild -version
echo "macOS SDK: $(xcrun --sdk macosx --show-sdk-version) in $(xcrun --sdk macosx --show-sdk-path)"
xcrun clang --version
# sed reads to the end: with head, ld could stop on a closed pipe and fail the script.
xcrun ld -v 2>&1 | sed -n 1,2p
# The linker the official x2t was linked with; base.pri asks for it from Xcode 15 on.
echo "ld-classic: $(xcrun --find ld-classic 2> /dev/null || echo "not found")"
echo "::endgroup::"

echo "::group::Tools"
echo "bash: $BASH_VERSION"
echo "python3: $(command -v python3), $(python3 --version 2>&1)"
echo "git: $(git --version)"
echo "make: $(make --version | head -1)"
echo "zip: $(zip -v | sed -n 2p)"
echo "unzip: $(unzip -v | head -1)"
echo "curl: $(curl --version | head -1)"
echo "qmake on the host: $(command -v qmake || echo none)"
echo "brew: $(command -v brew || echo none)"
echo "::endgroup::"

WORK="$HOME/x2t-work"
mkdir -p "$WORK"
{
    echo "WORK=$WORK"
    echo "DEVELOPER_DIR=$DEVELOPER_DIR"
} >> "$GITHUB_ENV"
echo "Work folder: $WORK"

{
    echo "- Xcode: $(xcrun xcodebuild -version | paste -sd ' ' -), macOS SDK $(xcrun --sdk macosx --show-sdk-version), $(xcrun clang --version | head -1), in $DEVELOPER_DIR"
    echo "- Xcodes on the runner: $(ls -d /Applications/Xcode*.app 2> /dev/null | sed 's|/Applications/||' | paste -sd ' ' -)"
    echo "- Free disk on /: $(df -g / | awk 'NR == 2 {print $4}') GB at the start"
    echo "- Work folder: $WORK"
} >> "$LOG_DIR/facts.md"
