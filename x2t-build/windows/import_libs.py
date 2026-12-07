#!/usr/bin/env python3
"""Makes the import libraries x2t.exe links against, from the DLLs of the official zip.

The official zip has the 17 DLLs x2t loads and no .lib. An import library only
says "this name is in that DLL", so it can be written from the export table of
the DLL: one module definition file (.def) per DLL, then the librarian.

  1. NAME.def: every export of NAME.dll that has a name. An export that is not
     in a section with code is marked DATA, so that the library gives no call
     stub for it.
  2. NAME.lib: "lib /def" of Visual Studio, or llvm-dlltool on other hosts.
  3. The check: every symbol the official x2t.exe imports from the 17 DLLs has
     to be in the library of that DLL. The symbols are read back from the .lib
     files, not from the .def files.

The makefile of x2t also names icuuc.lib. The official x2t.exe imports nothing
from ICU, so that library is only there for the link to find it: it is made the
same way from icuuc74.dll, into ICU_DIR, and is not part of the check.

Usage: import_libs.py OFFICIAL_DIR OUT_DIR [ICU_DIR]
  OFFICIAL_DIR  the unpacked official zip (x2t.exe and the DLLs)
  OUT_DIR       gets NAME.def and NAME.lib for each of the 17
  ICU_DIR       gets icuuc.def and icuuc.lib
Environment:
  X2T_LIBRARIAN   "lib" (default on Windows, needs vcvarsall) or "llvm-dlltool"
Exit code 1 when a library cannot be made or a symbol is missing. The last line
starts with OK or ERROR.
"""

import os
import struct
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pe import PE  # noqa: E402

# The libraries x2t loads (ADD_DEPENDENCY in X2tConverter.pri), in that order.
LIBS = ("graphics kernel UnicodeConverter kernel_network Fb2File PdfFile HtmlFile2 EpubFile XpsFile "
        "OFDFile DjVuFile doctrenderer DocxRenderer IWorkFile HWPFile StarMathConverter ooxmlsignature").split()
# The ICU library the makefile of x2t names, and the DLL of the zip it stands for.
ICU_LIB = "icuuc"
ICU_DLL = "icuuc74.dll"
IMPORT_PREFIX = "__imp_"


def write_def(dll, path):
    """Writes the module definition file of a DLL and returns its exports."""
    exports = dll.exports()
    lines = ["LIBRARY " + dll.export_name(), "EXPORTS"]
    for export in exports:
        if export["kind"] == "forward":
            raise SystemExit("ERROR: " + dll.path + " forwards " + export["name"] + " to " + export["forwarder"])
        lines.append("    " + export["name"] + (" DATA" if export["kind"] == "data" else ""))
    with open(path, "w", newline="\r\n") as handle:
        handle.write("\n".join(lines) + "\n")
    return exports


def librarian():
    return os.environ.get("X2T_LIBRARIAN") or ("lib" if os.name == "nt" else "llvm-dlltool")


def make_lib(def_path, lib_path):
    """Runs the librarian. Its output is shown only when it fails."""
    if librarian() == "lib":
        command = ["lib", "/nologo", "/machine:x64", "/def:" + def_path, "/out:" + lib_path]
    else:
        command = [librarian(), "-m", "i386:x86-64", "-d", def_path, "-l", lib_path]
    done = subprocess.run(command, capture_output=True, text=True)
    if done.returncode != 0 or not os.path.isfile(lib_path):
        raise SystemExit("ERROR: " + " ".join(command) + " failed:\n" + done.stdout + done.stderr)


def lib_symbols(lib_path):
    """The symbols an import library defines, from its first linker member."""
    with open(lib_path, "rb") as handle:
        data = handle.read()
    if data[:8] != b"!<arch>\n":
        raise SystemExit("ERROR: " + lib_path + " is not a library")
    size = int(data[8 + 48:8 + 58])
    member = data[68:68 + size]
    count = struct.unpack_from(">I", member, 0)[0]
    names = member[4 + 4 * count:].split(b"\0")[:count]
    return set(name.decode("latin-1") for name in names)


def check_coverage(lib, wanted, exports, symbols):
    """Returns what x2t imports from this DLL and the library does not give."""
    kinds = dict((export["name"], export["kind"]) for export in exports)
    missing = []
    for name in wanted:
        if IMPORT_PREFIX + name not in symbols:
            missing.append(name + " (not in " + lib + ".lib)")
        elif kinds.get(name) == "code" and name not in symbols:
            missing.append(name + " (no call stub)")
    return missing


def make_icu_lib(official, icu_dir):
    """Makes icuuc.lib from the ICU DLL of the zip and says what it holds."""
    os.makedirs(icu_dir, exist_ok=True)
    exports = write_def(PE(official + "/" + ICU_DLL), icu_dir + "/" + ICU_LIB + ".def")
    make_lib(icu_dir + "/" + ICU_LIB + ".def", icu_dir + "/" + ICU_LIB + ".lib")
    data = [export for export in exports if export["kind"] == "data"]
    print(ICU_LIB + ".lib in " + icu_dir + ": " + str(len(exports)) + " exports of " + ICU_DLL
          + ", " + str(len(data)) + " of them data")


def main():
    if len(sys.argv) not in (3, 4):
        sys.exit(__doc__)
    official, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    os.makedirs(out, exist_ok=True)
    x2t_imports = dict((dll.lower(), names) for dll, names in PE(official + "/x2t.exe").imports())

    print("Librarian: " + librarian())
    print("| library | exports | of them data | x2t.exe imports | of them data | missing |")
    print("|---|---|---|---|---|---|")
    missing = []
    totals = [0, 0, 0, 0]
    for lib in LIBS:
        dll = PE(official + "/" + lib + ".dll")
        if dll.machine != "x64":
            raise SystemExit("ERROR: " + lib + ".dll is for " + dll.machine + ", not for x64")
        exports = write_def(dll, out + "/" + lib + ".def")
        make_lib(out + "/" + lib + ".def", out + "/" + lib + ".lib")
        wanted = x2t_imports.get(lib.lower() + ".dll", [])
        data = set(export["name"] for export in exports if export["kind"] == "data")
        lost = check_coverage(lib, wanted, exports, lib_symbols(out + "/" + lib + ".lib"))
        missing += [lib + ".dll: " + name for name in lost]
        row = [len(exports), len(data), len(wanted), len(data & set(wanted))]
        totals = [total + value for total, value in zip(totals, row)]
        print("| " + lib + " | " + " | ".join(str(value) for value in row) + " | " + str(len(lost)) + " |")
    print("| **all** | " + " | ".join(str(value) for value in totals) + " | " + str(len(missing)) + " |")
    print()
    if len(sys.argv) == 4:
        make_icu_lib(official, os.path.abspath(sys.argv[3]))

    for line in missing:
        print("missing: " + line)
    if missing:
        print("ERROR: " + str(len(missing)) + " symbols the official x2t.exe imports are not in the import libraries")
        sys.exit(1)
    print("OK: " + str(len(LIBS)) + " import libraries in " + out + "; they give the " + str(totals[2])
          + " symbols the official x2t.exe imports from those DLLs")


if __name__ == "__main__":
    main()
