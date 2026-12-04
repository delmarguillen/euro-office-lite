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
