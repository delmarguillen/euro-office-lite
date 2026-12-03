# Helpers that work the same on Linux and on macOS, which has no sha256sum and
# another stat. Source it:  . "$HERE/lib.sh"

sha256_of() { # FILE
    if command -v sha256sum > /dev/null; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

size_of() { # FILE
    wc -c < "$1" | tr -d ' '
}
