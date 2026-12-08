#!/usr/bin/env python3
"""Tells where the DLLs of a run of x2t.exe came from, as a Markdown table.

It reads the lists of loaded_modules.py for the official x2t.exe and for ours.
A DLL comes from one of three places: the folder of x2t.exe, the folder of
Windows, or somewhere else. Our x2t.exe passes when
  - the DLLs it loads from its folder are the ones the official x2t.exe loads
    from its own: the 17 of ONLYOFFICE, the 2 of ICU and those of the Visual
    C++ runtime (3 on x64, 2 on arm64), all the zip has (a DLL of the folder
    that neither loads from it is named in a note),
  - and nothing came from somewhere else.
Windows can report the same DLL twice: when two threads of its loader map it at
the same time, one of the two copies is dropped. Each DLL is counted once.

Usage: modules_report.py TITLE OFFICIAL_LIST OFFICIAL_DIR OWN_LIST OWN_DIR
Exit code 1 when our x2t.exe does not pass.
"""

import os
import sys


def read_list(path):
    with open(path, encoding="utf-8") as handle:
        return [line.strip() for line in handle if line.strip()]


def split(paths, folder):
    """Sorts the loaded DLLs by where they came from: (own folder, Windows, elsewhere)."""
    # The lists have the real paths, with every link on the way resolved.
    folder = os.path.normcase(os.path.realpath(folder))
    windows = os.path.normcase(os.path.normpath(os.environ.get("SystemRoot", "C:\\Windows")))
    own, system, other = [], set(), []
    # The first path is x2t.exe itself.
    for path in paths[1:]:
        place = os.path.normcase(os.path.normpath(os.path.dirname(path)))
        if place == folder:
            own.append(os.path.basename(path).lower())
        elif place == windows or place.startswith(windows + os.sep):
            system.add(os.path.basename(path).lower())
        elif path not in other:
            other.append(path)
    return sorted(set(own)), sorted(system), other


def dlls_of(folder):
    return sorted(name.lower() for name in os.listdir(folder) if name.lower().endswith(".dll"))


def main():
    if len(sys.argv) != 6:
        sys.exit(__doc__)
    title, official_list, official_dir, own_list, own_dir = sys.argv[1:6]
    official = split(read_list(official_list), official_dir)
    own = split(read_list(own_list), own_dir)
    print("### " + title)
    print()
    print("| x2t.exe | DLLs from its own folder | DLLs from the Windows folder | anything else |")
    print("|---|---|---|---|")
    for name, (mine, system, other) in (("official", official), ("own", own)):
        print("| %s | %d | %d | %s |" % (name, len(mine), len(system), " ".join(other) or "none"))
    print()
    print("From the folder of our x2t.exe: " + " ".join(own[0]))
    print()
    only_official = [name for name in official[1] if name not in own[1]]
    only_own = [name for name in own[1] if name not in official[1]]
    if only_official or only_own:
        print("Note: DLLs of Windows only the official x2t.exe loaded: " + (" ".join(only_official) or "none")
              + "; only ours: " + (" ".join(only_own) or "none"))
    else:
        print("Both load the same %d DLLs of Windows." % len(own[1]))
    print()
    problems = []
    not_loaded = [name for name in dlls_of(own_dir) if name not in own[0]]
    if not_loaded and own[0] == official[0]:
        print("Note: neither x2t.exe loads these DLLs of its folder from it: " + " ".join(not_loaded))
        print()
    elif not_loaded:
        problems.append("DLLs of its folder that were not loaded from it: " + " ".join(not_loaded))
    if own[2]:
        problems.append("DLLs from neither its folder nor Windows: " + " ".join(own[2]))
    if own[0] != official[0]:
        problems.append("the official x2t.exe loads other DLLs from its folder: " + " ".join(official[0]))
    for problem in problems:
        print("ERROR: " + problem)
    if problems:
        sys.exit(1)
    print("OK: our x2t.exe loads the %d DLLs of its folder from it, the same as the official one, and nothing"
          " from outside Windows" % len(own[0]))
    print()


if __name__ == "__main__":
    main()
