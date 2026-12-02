#!/usr/bin/env python3
"""recent_kept.py STORE PATH...

Whether every PATH is an entry of STORE, the recent-files.json of the app:
{"enabled": true, "files": [{"path": "...", "opened_at": N}, ...]}.
An entry matches a PATH when both name the same file (os.path.samefile), so
two spellings of one path match. Prints what it found on one line.
Exit status: 0 every PATH is an entry, 1 otherwise, 2 wrong arguments.
"""
import json
import os
import sys


def read_entries(store):
    """The paths of the entries of STORE, or None when it cannot be read."""
    try:
        with open(store, encoding="utf-8") as source:
            data = json.load(source)
    except (OSError, ValueError):
        return None
    if not isinstance(data, dict) or not isinstance(data.get("files"), list):
        return None
    return [entry.get("path", "") for entry in data["files"] if isinstance(entry, dict)]


def same_file(first, second):
    try:
        return os.path.samefile(first, second)
    except (OSError, ValueError):
        return False


def is_listed(path, entries):
    return any(same_file(path, entry) for entry in entries)


def missing_from(wanted, entries):
    return [os.path.basename(path) for path in wanted if not is_listed(path, entries)]


def main(argv):
    if len(argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    store, wanted = argv[1], argv[2:]
    entries = read_entries(store)
    if entries is None:
        print("{}: missing or not a list of recent files".format(store))
        return 1
    missing = missing_from(wanted, entries)
    found = len(wanted) - len(missing)
    line = "{}: {} entries, {} of the {} documents".format(store, len(entries), found, len(wanted))
    if missing:
        line += "; missing: " + ", ".join(missing)
    print(line)
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
