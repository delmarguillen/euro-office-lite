#!/usr/bin/env bash
# Prepares a GitHub-hosted Windows runner for the x2t build, under Git Bash:
# reports the machine, the Visual Studio toolsets and Windows SDKs it has and
# the tools the build uses, and picks the MSVC toolset and the Windows SDK to
# build with, for X2T_PLATFORM (win_64, default, or win_arm64).
# win_arm64 needs the arm64 compiler of MSVC 14.29 (v142). When the Visual Studio
# of the runner lacks it, it is added with the Visual Studio installer, from
# Microsoft, and the log says so.
# With "survey" it only reports: a runner without a usable toolset is no error.
# The work folder is the one of the official build. The compiler writes the
# path of three source files of OdfFile into x2t.exe (their __FILE__), and the
# official x2t.exe has them under C:\workspace\oo_release_v10.0.0\core.
# Usage: prepare-windows.sh LOG_DIR [survey]     (writes WORK=... to $GITHUB_ENV)
set -euo pipefail
LOG_DIR="$1"
MODE="${2:-build}"
PLATFORM="${X2T_PLATFORM:-win_64}"
# The component of the Visual Studio installer with the arm64 compiler of MSVC 14.29.
ARM64_COMPONENT="Microsoft.VisualStudio.Component.VC.14.29.16.11.ARM64"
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
echo "Processor architecture: ${PROCESSOR_ARCHITECTURE:-?}${PROCESSOR_ARCHITEW6432:+ (W6432 $PROCESSOR_ARCHITEW6432)}, ${PROCESSOR_IDENTIFIER:-?}"
echo "uname -m of Git Bash: $(uname -m)"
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
        for tools in "$vc"/Tools/MSVC/*/; do
            [ -d "$tools/bin" ] || continue
            echo "  $(basename "$tools"): compilers $(cd "$tools/bin" && ls -d Host*/* 2> /dev/null | while read -r pair; do [ -f "$pair/cl.exe" ] && echo "$pair"; done | paste -sd ' ' -)"
        done
        echo "Runtime to redistribute (VC/Redist/MSVC): $(names_in "$vc/Redist/MSVC")"
        for redist in "$vc"/Redist/MSVC/*/; do
            echo "  $(basename "$redist"): $(names_in "$redist" | tr ' ' '\n' | grep -v -i '\.exe$\|^debug' | paste -sd ' ' -); arm64 runtime: $(names_in "$redist/arm64/Microsoft.VC143.CRT")"
        done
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
for sdk in "$PROGRAMS_X86/Windows Kits/10/Lib"/*/; do
    echo "  $(basename "$sdk"): um $(names_in "$sdk/um"); ucrt $(names_in "$sdk/ucrt")"
done
echo "::endgroup::"

# The survey lists the components of each Visual Studio that are about C++,
# the Windows SDK or arm64, from the configuration its installer exports.
if [ "$MODE" = "survey" ] && [ -f "$VSWHERE" ]; then
    echo "::group::Visual Studio components (C++, SDK, arm64)"
    "$VSWHERE" -all -products '*' -prerelease -property installationPath | tr -d '\r' | while IFS= read -r install; do
        [ -n "$install" ] || continue
        config="$LOG_DIR/vs-$(basename "$install").vsconfig"
        "$PROGRAMS_X86/Microsoft Visual Studio/Installer/vs_installer.exe" export --installPath "$install" \
            --config "$(cygpath -w "$config")" --quiet > /dev/null 2>&1 || true
        echo "== $install: $(grep -c '"Microsoft' "$config" 2> /dev/null || echo 0) components in $(basename "$config")"
        grep -o '"Microsoft[^"]*"' "$config" 2> /dev/null | tr -d '"' | grep -i 'VC\.\|SDK\|ARM' | paste -sd ' ' - || true
    done
    echo "::endgroup::"
fi

# Whether some Visual Studio has the arm64 compiler of MSVC 14.29.
has_arm64_v142() {
    local install
    while IFS= read -r install; do
        [ -n "$install" ] || continue
        ls "$(cygpath -u "$install")"/VC/Tools/MSVC/14.29.*/bin/Hostx64/arm64/cl.exe > /dev/null 2>&1 && return 0
    done < <("$VSWHERE" -all -products '*' -property installationPath | tr -d '\r')
    return 1
}

if [ "$MODE" != "survey" ] && [ "$PLATFORM" = "win_arm64" ] && ! has_arm64_v142; then
    echo "::group::Adding $ARM64_COMPONENT"
    echo "::warning::no Visual Studio of the runner has the arm64 compiler of MSVC 14.29; adding $ARM64_COMPONENT"
    INSTALL="$("$VSWHERE" -latest -products '*' -property installationPath | tr -d '\r')"
    "$PROGRAMS_X86/Microsoft Visual Studio/Installer/vs_installer.exe" modify --installPath "$INSTALL" \
        --add "$ARM64_COMPONENT" --quiet --norestart --nocache 2>&1 | tail -20 || true
    has_arm64_v142 && echo "Added $ARM64_COMPONENT to $INSTALL" || echo "::warning::$ARM64_COMPONENT could not be added"
    echo "- Visual Studio: $ARM64_COMPONENT was missing and was added by the installer" >> "$LOG_DIR/facts.md"
    echo "::endgroup::"
fi

echo "::group::MSVC toolset for x2t"
STATUS=0
"$(python_cmd)" "$HERE/windows/msvc.py" "$WORK" > "$LOG_DIR/msvc.log" 2>&1 || STATUS=$?
cat "$LOG_DIR/msvc.log"
if [ "$STATUS" -ne 0 ] && [ "$MODE" = "survey" ]; then
    echo "::warning::no MSVC toolset for $PLATFORM here; see msvc.log"
elif [ "$STATUS" -ne 0 ]; then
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
echo "python: $(command -v python || echo none), $(python --version 2>&1 || true), $(python -c 'import platform, sys; print(platform.machine(), sys.maxsize > 2**32 and "64-bit" or "32-bit")' 2>&1 || true)"
echo "python3: $(command -v python3 || echo none)"
echo "py launcher: $(command -v py || echo none)"
echo "Pythons of the runner: $(names_in /c/hostedtoolcache/windows/Python)"
echo "git: $(git --version), core.autocrlf: $(git config --get core.autocrlf || echo "not set")"
echo "curl: $(curl --version | head -1)"
echo "unzip: $(command -v unzip > /dev/null && unzip -v | head -1 || echo "none, the next steps use windows/bin/unzip")"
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
