#!/usr/bin/env bash
# Prepares a GitHub-hosted Windows runner for the x2t build, under Git Bash:
# reports the machine, the Visual Studio toolsets and Windows SDKs it has and
# the tools the build uses, and picks the MSVC toolset and the Windows SDK to
# build with.
# The work folder is the one of the official build. The compiler writes the
# path of three source files of OdfFile into x2t.exe (their __FILE__), and the
# official x2t.exe has them under C:\workspace\oo_release_v10.0.0\core.
# Usage: prepare-windows.sh LOG_DIR      (writes WORK=... to $GITHUB_ENV)
set -euo pipefail
LOG_DIR="$1"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
. "$HERE/lib.sh"
mkdir -p "$LOG_DIR"
WORK="C:/workspace/oo_release_v10.0.0"
mkdir -p "$WORK"
PROGRAMS_X86="/c/Program Files (x86)"
VSWHERE="$PROGRAMS_X86/Microsoft Visual Studio/Installer/vswhere.exe"

# Lists a folder in one line, or says that it is not there.
names_in() { # DIR
    if [ -d "$1" ]; then
        ls "$1" | paste -sd ' ' -
    else
        echo "not there"
    fi
}

echo "::group::Runner"
uname -a
cmd //c ver | tr -d '\r' | grep . || true
echo "Image: ${ImageOS:-?} ${ImageVersion:-?}"
echo "CPU: $(nproc) x $(awk -F': ' '/model name/{print $2; exit}' /proc/cpuinfo)"
awk '/^MemTotal|^MemFree|^SwapTotal|^SwapFree/' /proc/meminfo
df -h
echo "::endgroup::"

echo "::group::Visual Studio"
echo "Folders: $(names_in "$PROGRAMS_X86/Microsoft Visual Studio"); $(names_in "/c/Program Files/Microsoft Visual Studio")"
if [ -f "$VSWHERE" ]; then
    "$VSWHERE" -all -products '*' -prerelease -format text | tr -d '\r' \
        | grep -E '^(instanceId|installationPath|installationVersion|displayName|isComplete|catalog_productLineVersion):' || true
    "$VSWHERE" -all -products '*' -prerelease -property installationPath | tr -d '\r' | while IFS= read -r install; do
        [ -n "$install" ] || continue
        vc="$(cygpath -u "$install")/VC"
        echo "== $install"
        echo "MSVC toolsets (VC/Tools/MSVC): $(names_in "$vc/Tools/MSVC")"
        echo "Runtime to redistribute (VC/Redist/MSVC): $(names_in "$vc/Redist/MSVC")"
        for file in "$vc"/Auxiliary/Build/Microsoft.VCToolsVersion.*.txt; do
            [ ! -f "$file" ] || echo "$(basename "$file"): $(tr -d '\r\n' < "$file")"
        done
        for msbuild in v160 v170 v180; do
            echo "Platform toolsets of MSBuild $msbuild: $(names_in "$(cygpath -u "$install")/MSBuild/Microsoft/VC/$msbuild/Platforms/x64/PlatformToolsets")"
        done
    done
else
    echo "no vswhere.exe in $VSWHERE"
fi
echo "Windows SDKs (Windows Kits/10/Include): $(names_in "$PROGRAMS_X86/Windows Kits/10/Include")"
echo "Windows SDK libraries (Windows Kits/10/Lib): $(names_in "$PROGRAMS_X86/Windows Kits/10/Lib")"
echo "::endgroup::"

echo "::group::MSVC toolset for x2t"
STATUS=0
"$(python_cmd)" "$HERE/windows/msvc.py" "$WORK" > "$LOG_DIR/msvc.log" 2>&1 || STATUS=$?
cat "$LOG_DIR/msvc.log"
if [ "$STATUS" -ne 0 ]; then
    echo "::error::no usable MSVC toolset; see msvc.log"
    exit 1
fi
if ! grep -q '^MSVC: .*of the official x2t.exe' "$LOG_DIR/msvc.log"; then
    echo "::warning::$(grep -m1 '^MSVC: ' "$LOG_DIR/msvc.log" | tr -d '\r')"
fi
if ! grep -q '^Windows SDK: .*of the official x2t.exe' "$LOG_DIR/msvc.log"; then
    echo "::warning::$(grep -m1 '^Windows SDK: ' "$LOG_DIR/msvc.log" | tr -d '\r')"
fi
echo "::endgroup::"

echo "::group::Tools"
echo "bash: $BASH_VERSION"
echo "python: $(command -v python || echo none), $(python --version 2>&1 || true)"
echo "python3: $(command -v python3 || echo none)"
echo "py launcher: $(command -v py || echo none)"
echo "Pythons of the runner: $(names_in /c/hostedtoolcache/windows/Python)"
echo "git: $(git --version), core.autocrlf: $(git config --get core.autocrlf || echo "not set")"
echo "curl: $(curl --version | head -1)"
echo "unzip: $(unzip -v | head -1)"
echo "zip: $(command -v zip || echo none)"
echo "7z: $(command -v 7z || echo none)"
echo "cmake: $(command -v cmake || echo none)"
echo "link of Git Bash: $(command -v link || echo none)"
echo "qmake on the host: $(command -v qmake || echo none)"
echo "::endgroup::"

echo "WORK=$WORK" >> "$GITHUB_ENV"
echo "Work folder: $WORK"

{
    echo "- $(grep -m1 '^MSVC: ' "$LOG_DIR/msvc.log" | tr -d '\r')"
    echo "- $(grep -m1 '^cl: ' "$LOG_DIR/msvc.log" | tr -d '\r')"
    echo "- $(grep -m1 '^Windows SDK: ' "$LOG_DIR/msvc.log" | tr -d '\r')"
    echo "- C runtime headers (UCRT): $(grep -m1 '^UCRTVersion: ' "$LOG_DIR/msvc.log" | tr -d '\r' | cut -d' ' -f2); $(grep -m1 '^SDK import libraries: ' "$LOG_DIR/msvc.log" | tr -d '\r')"
    echo "- Windows SDKs on the runner: $(grep '^  Windows SDK ' "$LOG_DIR/msvc.log" | tr -d '\r' | sed 's/^  Windows SDK //; s/ in .*: import libraries of build / (build /; s/$/)/' | paste -sd ' ' -)"
    echo "- Visual Studio on the runner: $(grep -c ' in .*: MSVC ' "$LOG_DIR/msvc.log") with C++ tools; $(grep ' in .*: MSVC ' "$LOG_DIR/msvc.log" | tr -d '\r' | sed 's/^  //' | paste -sd ';' -)"
    echo "- Free disk on C: $(df -BG --output=avail /c | tail -1 | tr -dc '0-9') GB at the start"
    echo "- Work folder: $WORK"
} >> "$LOG_DIR/facts.md"
