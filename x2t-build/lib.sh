# Helpers that work the same on Linux, on macOS, which has no sha256sum and
# another stat, and on Windows under Git Bash. Source it:  . "$HERE/lib.sh"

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

is_windows() {
    case "$(uname -s)" in
        MINGW* | MSYS*) return 0 ;;
    esac
    return 1
}

# The Python that runs the scripts. On Windows python3 can be the stub that
# opens the Store, and the real one is python.
python_cmd() {
    if is_windows; then
        echo python
    else
        echo python3
    fi
}

# The full path of a folder. On Windows as C:/..., which Git Bash and the
# Windows programs both read; /c/... is only read by Git Bash.
abs_dir() { # DIR
    if is_windows; then
        (cd "$1" && pwd -W)
    else
        (cd "$1" && pwd)
    fi
}

# Fails unless the git checkout DIR is at COMMIT and its files have no local changes.
# Files git does not track (downloads, build output) are not looked at.
check_checkout() { # DIR COMMIT NAME
    local actual changed
    actual="$(git -C "$1" rev-parse HEAD)"
    if [ "$actual" != "$2" ]; then
        echo "ERROR: $3 is at $actual, expected $2" >&2
        return 1
    fi
    changed="$(git -C "$1" status --porcelain --untracked-files=no)"
    if [ -n "$changed" ]; then
        echo "ERROR: $3 has local changes:" >&2
        echo "$changed" >&2
        return 1
    fi
}
