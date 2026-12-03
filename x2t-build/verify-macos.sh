# The part of verify.sh that depends on the system, for macOS. verify.sh sources it.

FRAMEWORK_COUNT=17

host_name() {
    echo "macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion))"
}

min_macos() { # FILE: the minimum macOS it asks for, and the SDK it was built with
    otool -l "$1" | awk '
        /cmd LC_BUILD_VERSION/ {key = "minos"; next}
        /cmd LC_VERSION_MIN_MACOSX/ {key = "version"; next}
        key != "" && /^Load command/ {exit}
        key != "" && $1 == key {min = $2}
        key != "" && $1 == "sdk" {sdk = $2}
        END {print min " (SDK " sdk ")"}'
}

search_paths() { # FILE: its LC_RPATH entries
    otool -l "$1" | awk '/cmd LC_RPATH$/ {getline; getline; print $2}' | paste -sd ' ' -
}

signature() { # FILE: who signed it, and the flags of the signature
    local info
    info="$(codesign -dvv "$1" 2>&1)"
    echo "$(echo "$info" | sed -n -E 's/^(Signature|Authority)=//p' | head -1), $(echo "$info" | grep -o 'flags=[^ ]*' | head -1)"
}

# Rows of the table of the report: | what | official | own |
binary_rows() { # OFFICIAL_DIR OWN_DIR
    echo "| x2t architecture | $(lipo -archs "$1/x2t") | $(lipo -archs "$2/x2t") |"
    echo "| x2t minimum macOS | $(min_macos "$1/x2t") | $(min_macos "$2/x2t") |"
    echo "| x2t search paths | $(search_paths "$1/x2t") | $(search_paths "$2/x2t") |"
    echo "| x2t signature | $(signature "$1/x2t") | $(signature "$2/x2t") |"
}

# Compares every file but x2t; the frameworks are folders with symbolic links.
own_libraries_are_official() {
    diff -r -q -x x2t "$OFFICIAL" "$OWN" > /dev/null
}

library_notes() {
    return 0
}

# The files dyld loads when the x2t of DIR starts, one per line.
loaded_libraries() { # DIR
    (cd "$1" && DYLD_PRINT_LIBRARIES=1 ./x2t < /dev/null 2>&1 || true) \
        | sed -n -E 's/^dyld(\[[0-9]+\])?: (loaded: )?<[0-9A-Fa-f-]+> //p'
}

# Writes the list for one build and prints its row. Fails when x2t does not load
# the 17 frameworks of its own folder, or loads a file that is neither there nor
# part of the system.
check_loaded() { # BUILD DIR OUT_DIR
    local list="$3/loaded-libraries-$1.txt" here real own system other
    here="$2"
    real="$(cd "$2" && pwd -P)"
    loaded_libraries "$2" > "$list"
    own="$(grep -c -E "^($here|$real)/[^/]+\.framework/" "$list")"
    system="$(grep -c -E '^(/usr/lib/|/System/)' "$list")"
    other="$(grep -v -E "^($here|$real)/|^(/usr/lib/|/System/)" "$list" | paste -sd ' ' -)"
    echo "| $1 | $own | $system | ${other:-none} |"
    [ "$own" -eq "$FRAMEWORK_COUNT" ] && [ -z "$other" ]
}

platform_checks() { # OUT_DIR
    local status=0
    echo "## Libraries loaded at start (DYLD_PRINT_LIBRARIES=1)"
    echo
    echo "| x2t | frameworks of its own folder | system libraries | anything else |"
    echo "|---|---|---|---|"
    check_loaded official "$1/x2t-official" "$1" || true
    check_loaded own "$1/x2t-own" "$1" || status=1
    echo
    echo "The lists are in loaded-libraries-official.txt and loaded-libraries-own.txt."
    echo
    return "$status"
}
