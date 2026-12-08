#!/usr/bin/env python3
"""Compares two x2t.exe, ours and the official one, as Markdown.

The two cannot be the same file: the official one carries the Authenticode
signature of its maker, and a link without /Brepro writes its time into the
headers. So this reads both files and compares what the build decides: the
headers, the tools the linker recorded, each section, the DLLs and the symbols
imported and exported. Then it compares the bytes with the signature, the
checksum and the time stamps left out.
Where the code of the two has the same size, it also says how the bytes differ:
when the linker only moved the data, every difference is an address that is
higher or lower by the same amount, and the instructions are the same.
The last line starts with SAME or DIFFERENT. The exit code is 0 either way: who
calls it decides. The workflow asks for SAME for the build at the tag.

Usage: compare_official.py OUR_EXE OFFICIAL_EXE [OUR_NAME OFFICIAL_NAME]
       compare_official.py --rows OFFICIAL_EXE OUR_EXE     rows for the table of verify.sh
       compare_official.py --dependents EXE                the DLLs of its import table
It reads the files itself and runs on any system.
"""

import datetime
import hashlib
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pe import PE, DIR_CERTIFICATE, DIR_DEBUG, DIR_EXPORT, DIR_RESOURCE  # noqa: E402

SUBSYSTEMS = {2: "Windows GUI", 3: "Windows console"}
# Bits of DllCharacteristics that the linker options of the build set.
CHARACTERISTICS = {0x20: "HIGHENTROPYVA", 0x40: "DYNAMICBASE", 0x100: "NXCOMPAT", 0x4000: "GUARD_CF",
                   0x8000: "TERMINAL_SERVER_AWARE"}


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def link_time(pe):
    """The time stamp of the header as a date. With /Brepro it is a hash, not a time."""
    if any(entry["type"] == "REPRO" for entry in pe.debug_entries()):
        return "0x%08X (a hash: linked with /Brepro)" % pe.timestamp
    moment = datetime.datetime.fromtimestamp(pe.timestamp, datetime.timezone.utc)
    return moment.strftime("%Y-%m-%d %H:%M:%S UTC")


def characteristics(pe):
    names = [name for bit, name in sorted(CHARACTERISTICS.items()) if pe.dll_characteristics & bit]
    return " ".join(names) or "none"


def signature(pe):
    size = pe.certificate_size()
    return "Authenticode, %d bytes" % size if size else "none"


def import_summary(pe):
    imports = pe.imports()
    return "%d DLLs, %d symbols" % (len(imports), sum(len(names) for _, names in imports))


def normalised(pe):
    """The bytes of the file without what two links of the same objects differ in.

    Left out: the signature, which is added after the link; the checksum; the
    time stamps of the header, of the export table and of the debug directory.
    """
    data = bytearray(pe.data)
    offset, size = pe.directory(DIR_CERTIFICATE)
    if size:
        del data[offset:]
        struct.pack_into("<II", data, pe.optional_offset + 112 + 8 * DIR_CERTIFICATE, 0, 0)
    struct.pack_into("<I", data, pe.pe_offset + 8, 0)
    struct.pack_into("<I", data, pe.optional_offset + 64, 0)
    rva, size = pe.directory(DIR_EXPORT)
    if rva:
        struct.pack_into("<I", data, pe.offset_of(rva) + 4, 0)
    rva, size = pe.directory(DIR_DEBUG)
    if rva:
        for index in range(size // 28):
            struct.pack_into("<I", data, pe.offset_of(rva) + 28 * index + 4, 0)
    return bytes(data).rstrip(b"\0")


def differing_bytes(ours, theirs):
    return sum(1 for a, b in zip(ours, theirs) if a != b) + abs(len(ours) - len(theirs))


def table(rows, ours_name, theirs_name):
    print("| | " + ours_name + " | " + theirs_name + " |")
    print("|---|---|---|")
    for name, ours, theirs in rows:
        mark = "" if ours == theirs else " **≠**"
        print("| " + name + mark + " | " + str(ours) + " | " + str(theirs) + " |")
    print()


def header_rows(ours, theirs):
    def row(name, value):
        return (name, value(ours), value(theirs))
    return [
        row("size (bytes)", lambda pe: len(pe.data)),
        row("sha256", lambda pe: sha256(pe.data)),
        row("machine", lambda pe: pe.machine + (" (" + pe.hybrid() + ")" if pe.hybrid() else "")),
        row("linker version", lambda pe: pe.linker),
        row("tools (Rich header)", lambda pe: pe.tools()),
        row("subsystem", lambda pe: SUBSYSTEMS.get(pe.subsystem, str(pe.subsystem)) + " " + pe.subsystem_version),
        row("image version", lambda pe: pe.image_version),
        row("image base", lambda pe: hex(pe.image_base)),
        row("DLL characteristics", characteristics),
        row("stack reserve", lambda pe: pe.stack_reserve),
        row("entry point", lambda pe: hex(pe.entry_point)),
        row("link time", link_time),
        row("debug directory", lambda pe: ", ".join(entry["type"] for entry in pe.debug_entries()) or "none"),
        row("resources (bytes)", lambda pe: pe.directory(DIR_RESOURCE)[1]),
        row("signature", signature),
        row("imports", import_summary),
        row("exports", lambda pe: len(pe.exports())),
    ]


def compare_sections(ours, theirs):
    """Prints one row per section and returns how many sections are not the same."""
    print("| section | virtual size | bytes in the file | same bytes |")
    print("|---|---|---|---|")
    different = 0
    names = [section["name"] for section in ours.sections]
    names += [section["name"] for section in theirs.sections if section["name"] not in names]
    for name in names:
        mine = next((s for s in ours.sections if s["name"] == name), None)
        other = next((s for s in theirs.sections if s["name"] == name), None)
        if mine is None or other is None:
            different += 1
            print("| " + name + " | only in " + ("ours" if mine else "the other") + " | | no |")
            continue
        same = ours.section_bytes(mine) == theirs.section_bytes(other)
        different += 0 if same else 1
        print("| %s | %d / %d | %d / %d | %s |" % (name, mine["virtual_size"], other["virtual_size"],
                                                   mine["raw_size"], other["raw_size"], "yes" if same else "no"))
    print()
    return different


def changed_values(mine, other):
    """How two byte strings of the same length differ: (bytes, places, {change: places}).

    A place is a run of bytes that differ. Read as a 32-bit number from its
    first byte, it gives the change between the two; a place cut short by the
    next one is read up to it.
    """
    differing = [index for index in range(len(mine)) if mine[index] != other[index]]
    starts = [index for position, index in enumerate(differing)
              if position == 0 or differing[position - 1] != index - 1]
    changes = {}
    for position, start in enumerate(starts):
        end = starts[position + 1] if position + 1 < len(starts) else len(mine)
        width = min(4, end - start)
        change = (int.from_bytes(other[start:start + width], "little")
                  - int.from_bytes(mine[start:start + width], "little")) % (1 << (8 * width))
        if change >= 1 << (8 * width - 1):
            change -= 1 << (8 * width)
        changes[change] = changes.get(change, 0) + 1
    return len(differing), len(starts), changes


def compare_code(ours, theirs, ours_name, theirs_name):
    """Says how the code and the table of functions differ when their sizes are the same."""
    for name in (".text", ".pdata"):
        mine = next((s for s in ours.sections if s["name"] == name), None)
        other = next((s for s in theirs.sections if s["name"] == name), None)
        if mine is None or other is None or mine["virtual_size"] != other["virtual_size"]:
            continue
        count, places, changes = changed_values(ours.section_bytes(mine), theirs.section_bytes(other))
        if count == 0:
            continue
        ranked = sorted(changes.items(), key=lambda item: -item[1])
        if len(ranked) == 1:
            amount = ranked[0][0]
            print('- %s: %d bytes differ, in %d places; every one is an address, %d %s in "%s"'
                  % (name, count, places, abs(amount), "lower" if amount > 0 else "higher", ours_name))
        else:
            parts = ", ".join("%+d in %d places" % (-amount, number) for amount, number in ranked[:4])
            print("- %s: %d bytes differ, in %d places; the values of %s against %s: %s%s"
                  % (name, count, places, ours_name, theirs_name, parts, " and others" if len(ranked) > 4 else ""))
    print()


def compare_imports(ours, theirs):
    """Prints what differs in the import tables and returns whether they are the same."""
    mine, other = ours.imports(), theirs.imports()
    same_order = [dll.lower() for dll, _ in mine] == [dll.lower() for dll, _ in other]
    my_symbols = set((dll.lower(), name) for dll, names in mine for name in names)
    other_symbols = set((dll.lower(), name) for dll, names in other for name in names)
    print("- DLLs of the import table: %d / %d, %s" % (len(mine), len(other),
          "the same ones in the same order" if same_order else "NOT the same list"))
    print("- Imported symbols: %d / %d; only in ours: %d; only in the other: %d"
          % (len(my_symbols), len(other_symbols), len(my_symbols - other_symbols), len(other_symbols - my_symbols)))
    for dll, name in sorted(my_symbols - other_symbols)[:20]:
        print("  - only in ours: " + dll + " " + name)
    for dll, name in sorted(other_symbols - my_symbols)[:20]:
        print("  - only in the other: " + dll + " " + name)
    if not same_order:
        print("  - ours: " + " ".join(dll for dll, _ in mine))
        print("  - the other: " + " ".join(dll for dll, _ in other))
    my_exports = sorted(export["name"] for export in ours.exports())
    other_exports = sorted(export["name"] for export in theirs.exports())
    print("- Exported symbols: %d / %d, %s" % (len(my_exports), len(other_exports),
          "the same names" if my_exports == other_exports else "NOT the same names"))
    print()
    return same_order and my_symbols == other_symbols and my_exports == other_exports


def compare(ours_path, theirs_path, ours_name, theirs_name):
    ours, theirs = PE(ours_path), PE(theirs_path)
    print("## " + ours_name + " against " + theirs_name)
    print()
    table(header_rows(ours, theirs), ours_name, theirs_name)
    print("Sections (" + ours_name + " / " + theirs_name + "):")
    print()
    different_sections = compare_sections(ours, theirs)
    compare_code(ours, theirs, ours_name, theirs_name)
    same_imports = compare_imports(ours, theirs)
    mine, other = normalised(ours), normalised(theirs)
    print("Without the signature, the checksum and the time stamps: %d and %d bytes, sha256 %s and %s"
          % (len(mine), len(other), sha256(mine)[:16], sha256(other)[:16]))
    print()
    imports_text = "the same DLLs, imports and exports" if same_imports else "other DLLs, imports or exports"
    if mine == other:
        print("SAME: apart from the signature, the checksum and the time stamps, the two files are the same bytes")
        return
    print("DIFFERENT: %d of %d sections have other bytes, %d bytes differ without signature and time stamps; %s"
          % (different_sections, len(ours.sections), differing_bytes(mine, other), imports_text))


def rows_for_verify(official_path, own_path):
    """Rows of the table of verify.sh: | what | official | own |"""
    official, own = PE(official_path), PE(own_path)
    for name, value in [
            ("x2t.exe machine, subsystem", lambda pe: pe.machine + ", " + SUBSYSTEMS.get(pe.subsystem, "?")
             + " " + pe.subsystem_version),
            ("x2t.exe linker, tools", lambda pe: pe.linker + "; " + pe.tools()),
            ("x2t.exe link time", link_time),
            ("x2t.exe imports", import_summary),
            ("x2t.exe signature", signature)]:
        print("| " + name + " | " + str(value(official)) + " | " + str(value(own)) + " |")


def dependents(path):
    for dll, names in PE(path).imports():
        print(dll + " (" + str(len(names)) + " symbols)")


def main():
    # The report has a sign that the code page of a Windows console cannot write.
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    arguments = sys.argv[1:]
    if len(arguments) == 3 and arguments[0] == "--rows":
        return rows_for_verify(arguments[1], arguments[2])
    if len(arguments) == 2 and arguments[0] == "--dependents":
        return dependents(arguments[1])
    if len(arguments) == 2:
        return compare(arguments[0], arguments[1], "ours", "official")
    if len(arguments) == 4:
        return compare(arguments[0], arguments[1], arguments[2], arguments[3])
    sys.exit(__doc__)


if __name__ == "__main__":
    main()
