#!/usr/bin/env python3
"""Compares the x2t built at the tag with the official macOS x2t, as Markdown.

The two cannot be the same file: the official one carries the signature of
ONLYOFFICE and ours an ad hoc one. So this reads both Mach-O files and compares
what the build decides: the load commands, each section and the imported symbols.
The last line starts with SAME or DIFFERENT. The exit code is 0 either way: the
comparison is a report, not a check.

Usage: compare_official.py OUR_X2T OFFICIAL_X2T
It reads the files itself and runs on any system. The imported symbols need nm
(Xcode) or llvm-nm; without them that part is left out.
"""

import hashlib
import shutil
import struct
import subprocess
import sys

MH_MAGIC_64 = 0xFEEDFACF
LC_REQ_DYLD = 0x80000000
LC_SEGMENT_64 = 0x19
LC_LOAD_DYLIB = 0x0C
LC_CODE_SIGNATURE = 0x1D
LC_UUID = 0x1B
LC_VERSION_MIN_MACOSX = 0x24
LC_BUILD_VERSION = 0x32
LC_RPATH = 0x1C | LC_REQ_DYLD
S_ZEROFILL = 0x1
COMMAND_NAMES = {
    0x02: "SYMTAB", 0x0B: "DYSYMTAB", 0x0C: "LOAD_DYLIB", 0x0E: "LOAD_DYLINKER",
    0x19: "SEGMENT_64", 0x1B: "UUID", 0x1D: "CODE_SIGNATURE", 0x24: "VERSION_MIN_MACOSX",
    0x26: "FUNCTION_STARTS", 0x29: "DATA_IN_CODE", 0x2A: "SOURCE_VERSION", 0x32: "BUILD_VERSION",
    0x22 | LC_REQ_DYLD: "DYLD_INFO_ONLY", 0x28 | LC_REQ_DYLD: "MAIN", 0x1C | LC_REQ_DYLD: "RPATH",
    0x33 | LC_REQ_DYLD: "DYLD_EXPORTS_TRIE", 0x34 | LC_REQ_DYLD: "DYLD_CHAINED_FIXUPS",
}
TOOL_NAMES = {1: "clang", 2: "swift", 3: "ld", 4: "lld"}


def text(raw):
    return raw.split(b"\0", 1)[0].decode("utf-8", "replace")


def version(number):
    """A.B.C packed as 16.8.8 bits, without a trailing .0."""
    parts = [number >> 16, (number >> 8) & 0xFF, number & 0xFF]
    if parts[2] == 0:
        parts.pop()
    return ".".join(str(part) for part in parts)


def read_macho(path):
    """Returns what the comparison needs of a thin 64-bit Mach-O file."""
    with open(path, "rb") as handle:
        data = handle.read()
    magic, _cpu, _sub, _type, command_count = struct.unpack_from("<5I", data, 0)
    if magic != MH_MAGIC_64:
        sys.exit(path + " is not a thin 64-bit Mach-O file")
    info = {
        "size": len(data), "sha256": hashlib.sha256(data).hexdigest(),
        "commands": [], "sections": {}, "libraries": [], "rpaths": [],
        "min_macos": "?", "sdk": "?", "tools": "not recorded", "uuid": "none", "signature": 0,
    }
    offset = 32
    for _ in range(command_count):
        command, size = struct.unpack_from("<2I", data, offset)
        info["commands"].append(COMMAND_NAMES.get(command, hex(command)))
        body = offset + 8
        if command == LC_SEGMENT_64:
            read_sections(data, offset, info["sections"])
        elif command == LC_LOAD_DYLIB:
            name_offset, _time, current, _compat = struct.unpack_from("<4I", data, body)
            info["libraries"].append(text(data[offset + name_offset:offset + size]) + " " + version(current))
        elif command == LC_RPATH:
            name_offset = struct.unpack_from("<I", data, body)[0]
            info["rpaths"].append(text(data[offset + name_offset:offset + size]))
        elif command == LC_UUID:
            info["uuid"] = data[body:body + 16].hex()
        elif command == LC_VERSION_MIN_MACOSX:
            minimum, sdk = struct.unpack_from("<2I", data, body)
            info["min_macos"], info["sdk"] = version(minimum), version(sdk)
        elif command == LC_BUILD_VERSION:
            _platform, minimum, sdk, tool_count = struct.unpack_from("<4I", data, body)
            info["min_macos"], info["sdk"] = version(minimum), version(sdk)
            tools = [struct.unpack_from("<2I", data, body + 16 + 8 * i) for i in range(tool_count)]
            info["tools"] = ", ".join(TOOL_NAMES.get(tool, str(tool)) + " " + version(number) for tool, number in tools)
        elif command == LC_CODE_SIGNATURE:
            info["signature"] = struct.unpack_from("<2I", data, body)[1]
        offset += size
    return info


def read_sections(data, offset, sections):
    """Adds size and sha256 of each section of the segment command at offset."""
    segment = text(data[offset + 8:offset + 24])
    file_offset, file_size = struct.unpack_from("<2Q", data, offset + 40)
    section_count = struct.unpack_from("<I", data, offset + 64)[0]
    if section_count == 0:
        # __LINKEDIT: symbols, relocations and the signature, with no sections.
        sections[segment] = (file_size, "")
    for index in range(section_count):
        at = offset + 72 + 80 * index
        name = segment + "," + text(data[at:at + 16])
        size = struct.unpack_from("<Q", data, at + 40)[0]
        start, _align, _reloff, _nreloc, flags = struct.unpack_from("<5I", data, at + 48)
        content = b"" if flags & 0xFF == S_ZEROFILL else data[start:start + size]
        sections[name] = (size, hashlib.sha256(content).hexdigest())


def imported_symbols(path):
    """The undefined symbols with the library each comes from, or None without nm."""
    for tool in ("nm", "llvm-nm"):
        if shutil.which(tool) is None:
            continue
        # The nm of GNU does not know -m and fails; the ones of Xcode and LLVM do.
        done = subprocess.run([tool, "-m", "-u", path], capture_output=True, text=True)
        if done.returncode == 0:
            return set(" ".join(line.split()) for line in done.stdout.splitlines() if line.strip())
    return None


def row(label, official, ours):
    mark = "" if official == ours else " ≠"
    print("| " + label + mark + " | " + str(official) + " | " + str(ours) + " |")


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    ours, official = read_macho(sys.argv[1]), read_macho(sys.argv[2])

    print("| | official | ours |")
    print("|---|---|---|")
    row("size (bytes)", official["size"], ours["size"])
    row("sha256", official["sha256"], ours["sha256"])
    row("minimum macOS", official["min_macos"], ours["min_macos"])
    row("SDK", official["sdk"], ours["sdk"])
    row("tools in LC_BUILD_VERSION", official["tools"], ours["tools"])
    row("UUID", official["uuid"], ours["uuid"])
    row("search paths (LC_RPATH)", " ".join(official["rpaths"]), " ".join(ours["rpaths"]))
    row("libraries loaded", len(official["libraries"]), len(ours["libraries"]))
    row("signature (bytes)", official["signature"], ours["signature"])
    row("load commands", " ".join(official["commands"]), " ".join(ours["commands"]))
    print()
    for library in sorted(set(official["libraries"]) ^ set(ours["libraries"])):
        owner = "official" if library in official["libraries"] else "ours"
        print("- library only in " + owner + ": " + library)

    print()
    print("| section | official (bytes) | ours (bytes) | same bytes |")
    print("|---|---|---|---|")
    different = []
    names = list(official["sections"]) + [name for name in ours["sections"] if name not in official["sections"]]
    for name in names:
        theirs, mine = official["sections"].get(name), ours["sections"].get(name)
        if theirs is None or mine is None:
            same = "only in " + ("ours" if theirs is None else "official")
        elif name == "__LINKEDIT":
            same = "holds the signature"
        else:
            same = "yes" if theirs == mine else "no"
        if same not in ("yes", "holds the signature"):
            different.append(name)
        print("| " + name + " | " + str(theirs[0] if theirs else "") + " | " + str(mine[0] if mine else "") + " | " + same + " |")

    print()
    theirs, mine = imported_symbols(sys.argv[2]), imported_symbols(sys.argv[1])
    if theirs is None or mine is None:
        print("Imported symbols: not compared, there is no nm that reads Mach-O files.")
    else:
        print("Imported symbols: " + str(len(theirs)) + " official, " + str(len(mine)) + " ours, "
              + str(len(theirs & mine)) + " in both.")
        for symbol in sorted(theirs - mine):
            print("- only official: " + symbol)
        for symbol in sorted(mine - theirs):
            print("- only ours: " + symbol)
        if theirs != mine:
            different.append("imported symbols")

    print()
    if different:
        print("DIFFERENT: " + str(len(different)) + " of " + str(len(names)) + " sections or lists differ: " + ", ".join(different))
    else:
        print("SAME: every section has the same bytes; only the signature differs")


if __name__ == "__main__":
    main()
