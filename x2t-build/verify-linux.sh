# The part of verify.sh that depends on the system, for Linux. verify.sh sources it.

max_symbol() { objdump -T "$1" 2>/dev/null | { grep -oE "$2_[0-9]+(\.[0-9]+)*" || true; } | sort -uV | tail -1; }
elf_machine() { readelf -h "$1" 2>/dev/null | sed -n 's/^ *Machine: *//p'; }

host_name() {
    . /etc/os-release && echo "$PRETTY_NAME"
}

# Rows of the table of the report: | what | official | own |
binary_rows() { # OFFICIAL_DIR OWN_DIR
    echo "| x2t machine | $(elf_machine "$1/x2t") | $(elf_machine "$2/x2t") |"
    echo "| x2t highest GLIBC / GLIBCXX | $(max_symbol "$1/x2t" GLIBC) / $(max_symbol "$1/x2t" GLIBCXX) | $(max_symbol "$2/x2t" GLIBC) / $(max_symbol "$2/x2t" GLIBCXX) |"
}

own_libraries_are_official() {
    local f
    for f in "$OWN"/*.so*; do
        cmp -s "$f" "$OFFICIAL/$(basename "$f")" || return 1
    done
}

# For the full route, whose libraries are our own.
library_notes() {
    local f name
    echo "Highest GLIBC symbol version needed by each library (official / own):"
    echo
    for f in "$OWN"/*.so*; do
        name="$(basename "$f")"
        echo "- $name: $(max_symbol "$OFFICIAL/$name" GLIBC) / $(max_symbol "$f" GLIBC)"
    done
    echo
}

# Nothing more to check on Linux: the loader takes the libraries of the folder
# of x2t because the scripts set LD_LIBRARY_PATH to it.
platform_checks() { # OUT_DIR
    return 0
}
