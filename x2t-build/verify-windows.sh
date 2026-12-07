# The part of verify.sh that depends on the system, for Windows under Git Bash.
# verify.sh sources it.

# The executable has an extension, and Python has to write UTF-8 into the reports.
EXE=".exe"
export PYTHONUTF8=1
WINDOWS_DIR="$HERE/windows"

host_name() {
    cmd //c ver | tr -d '\r' | grep -m1 . || echo "Windows"
}

# Git Bash is an x64 program, so uname -m says x86_64 on Windows arm64 too. This is
# the machine of Windows itself.
host_machine() {
    powershell -NoProfile -Command '[System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture' 2>/dev/null \
        | tr -d '\r' | grep -m1 . || uname -m
}

# Rows of the table of the report: | what | official | own |
binary_rows() { # OFFICIAL_DIR OWN_DIR
    "$PYTHON" "$WINDOWS_DIR/compare_official.py" --rows "$1/x2t.exe" "$2/x2t.exe"
}

# Compares every file but x2t.exe.
own_libraries_are_official() {
    diff -r -q -x x2t.exe "$OFFICIAL" "$OWN" > /dev/null
}

library_notes() {
    return 0
}

# The DLLs the import table of x2t.exe names: read by our own reader and, where
# Visual Studio is installed, by dumpbin as well.
static_dependents() { # OUT_DIR
    local build
    echo "## DLLs x2t.exe asks for (import table)"
    echo
    for build in official own; do
        "$PYTHON" "$WINDOWS_DIR/compare_official.py" --dependents "$1/x2t-$build/x2t.exe" > "$1/dependents-$build.txt"
    done
    if cmp -s "$1/dependents-official.txt" "$1/dependents-own.txt"; then
        echo "The same $(wc -l < "$1/dependents-own.txt" | tr -d ' ') DLLs, in the same order, with the same number of symbols from each, as the official x2t.exe:"
    else
        echo "NOT the same as the official x2t.exe (dependents-official.txt, dependents-own.txt). Ours:"
    fi
    echo
    sed 's/^/- /' "$1/dependents-own.txt"
    echo
    if "$PYTHON" "$WINDOWS_DIR/msvc.py" "$1/msvc" dumpbin //nologo //dependents "$(cygpath -w "$1/x2t-own/x2t.exe")" > "$1/dumpbin-own.txt" 2>&1; then
        echo "dumpbin /dependents names $(grep -c -i '^ *[^ ]*\.dll *$' "$1/dumpbin-own.txt") DLLs (dumpbin-own.txt)."
    else
        echo "dumpbin could not be run on this host (dumpbin-own.txt)."
    fi
    echo
    cmp -s "$1/dependents-official.txt" "$1/dependents-own.txt"
}

# Runs x2t.exe of each build and lists the DLLs Windows loads into it.
loaded_modules() { # OUT_DIR NAME [ARGUMENT...]: writes OUT_DIR/loaded-NAME-BUILD.txt
    local out="$1" name="$2" build
    shift 2
    for build in official own; do
        "$PYTHON" "$WINDOWS_DIR/loaded_modules.py" "$out/loaded-$name-$build.txt" "$out/x2t-$build/x2t.exe" "$@" \
            > "$out/loaded-$name-$build.log" 2>&1 || true
    done
}

modules_report() { # OUT_DIR NAME TITLE
    "$PYTHON" "$WINDOWS_DIR/modules_report.py" "$3" "$1/loaded-$2-official.txt" "$1/x2t-official" \
        "$1/loaded-$2-own.txt" "$1/x2t-own" 2>&1
}

platform_checks() { # OUT_DIR
    local status=0 out
    out="$1"
    static_dependents "$out" || status=1
    echo "## DLLs loaded when x2t.exe runs"
    echo
    echo "x2t.exe is started the way a debugger starts it, and Windows reports each DLL it loads (windows/loaded_modules.py)."
    echo
    loaded_modules "$out" start
    modules_report "$out" start "At the start, without arguments" || status=1
    # A conversion, for the DLLs x2t.exe may ask for while it works.
    mkdir -p "$out/loaded-conversion"
    cp "$ROUNDTRIP/src/fidelity.docx" "$out/loaded-conversion/in.docx"
    loaded_modules "$out" conversion "$(cygpath -w "$out/loaded-conversion/in.docx")" "$(cygpath -w "$out/loaded-conversion/out.odt")"
    modules_report "$out" conversion "During a conversion from DOCX to ODT" || status=1
    echo "The lists are in loaded-start-*.txt and loaded-conversion-*.txt."
    echo
    return "$status"
}
