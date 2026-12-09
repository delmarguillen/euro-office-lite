#!/usr/bin/env python3
"""Makes the official x2t zip of Windows arm64 from the Desktop Editors zip of ONLYOFFICE.

ONLYOFFICE publishes Desktop Editors for Windows arm64 as a zip, with x2t.exe
and the libraries it loads in converter/. The official zip of Windows x64 was
made the same way from the x64 one: the same files, and the Visual C++ runtime
next to them, because neither zip has it. Here:
  - the files of X2T_FILES, from converter/, byte for byte. Any other program,
    DLL or data file in converter/ stops it: it could be a new dependency;
  - the DLLs of the Visual C++ runtime that those files import, and the ones
    these import in turn, from RUNTIME_DIR: the arm64 folder of the runtime of
    a Visual Studio (VC/Redist/MSVC/<version>/arm64/Microsoft.VC143.CRT), or
    "auto" for the newest one of the Visual Studio of this host;
  - every program and DLL of converter/ has to be plain arm64 (not ARM64EC or
    ARM64X: those hold x64 code as well). The DLLs of the runtime may be
    ARM64X, as Visual Studio ships them for arm64: a plain arm64 process uses
    their arm64 code only. Every DLL a file imports has to be in the zip, be an
    API set or, on Windows, be in System32.
The same inputs give the same zip: the entries are sorted by name, each file
of converter/ keeps its date, the runtime gets the date of x2t.exe, and there
are no extra fields. The compression is the zlib of Python, at level 9.
Writes OUT_ZIP and OUT_ZIP.sha256, and prints one row per file.

Usage: official_zip.py DESKTOP_ZIP RUNTIME_DIR OUT_ZIP
"""

import glob
import hashlib
import io
import os
import subprocess
import sys
import zipfile
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pe import PE  # noqa: E402

MACHINE = "arm64"
FOLDER = "converter/"
# What the x64 zip has of converter/ (extract-x2t-windows.yml), the same names.
X2T_FILES = ("x2t.exe DjVuFile.dll doctrenderer.dll DocxRenderer.dll EpubFile.dll Fb2File.dll graphics.dll "
             "HtmlFile2.dll HWPFile.dll icudt74.dll icuuc74.dll IWorkFile.dll kernel.dll kernel_network.dll "
             "OFDFile.dll ooxmlsignature.dll PdfFile.dll StarMathConverter.dll UnicodeConverter.dll XpsFile.dll "
             "icudtl.dat icudtl_extra.dat").split()
BINARY_EXTENSIONS = (".exe", ".dll", ".dat")
RUNTIME_GLOB = "VC/Redist/MSVC/*/arm64/Microsoft.VC143.CRT"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def version_key(folder):
    """The version of a folder VC/Redist/MSVC/<version>/...; a name that is no version sorts first."""
    name = folder.replace("\\", "/").split("/VC/Redist/MSVC/")[1].split("/")[0]
    return [int(part) for part in name.split(".")] if name.replace(".", "").isdigit() else [0]


def find_runtime():
    """The newest arm64 Visual C++ runtime of the newest Visual Studio of this host."""
    vswhere = os.environ.get("ProgramFiles(x86)", "") + "/Microsoft Visual Studio/Installer/vswhere.exe"
    if not os.path.isfile(vswhere):
        sys.exit("ERROR: no vswhere.exe in " + vswhere + "; give the runtime folder instead of auto")
    found = []
    for install in subprocess.check_output([vswhere, "-all", "-products", "*", "-property", "installationPath"],
                                           text=True).splitlines():
        found += glob.glob(install.strip().replace("\\", "/") + "/" + RUNTIME_GLOB)
    if not found:
        sys.exit("ERROR: no Visual Studio of this host has " + RUNTIME_GLOB)
    return sorted(found, key=version_key)[-1]


def converter_files(desktop):
    """The files of X2T_FILES from converter/: {name: (bytes, date)}."""
    entries = dict((info.filename, info) for info in desktop.infolist())
    files = {}
    for name in X2T_FILES:
        info = entries.get(FOLDER + name)
        if info is None:
            sys.exit("ERROR: the Desktop Editors zip has no " + FOLDER + name)
        files[name] = (desktop.read(info), info.date_time)
    for path in entries:
        name = path[len(FOLDER):]
        if not path.startswith(FOLDER) or "/" in name or not name.lower().endswith(BINARY_EXTENSIONS):
            continue
        if name not in X2T_FILES:
            sys.exit("ERROR: " + path + " is not in X2T_FILES: a new dependency of x2t? Look at it first")
    return files


def read_pe(name, data, runtime=()):
    """The PE of a file of the zip, checked to be arm64: plain, or ARM64X for a DLL of the runtime."""
    pe = PE(name, data)
    if pe.machine != MACHINE:
        sys.exit("ERROR: " + name + " is for " + pe.machine + ", not for " + MACHINE)
    if pe.hybrid() and not (pe.hybrid() == "ARM64X" and name.lower() in runtime):
        sys.exit("ERROR: " + name + " is " + pe.hybrid() + ", not plain " + MACHINE)
    return pe


def is_program(name):
    return name.lower().endswith((".exe", ".dll"))


def runtime_files(files, runtime_dir):
    """The DLLs of the runtime folder that the files import, directly or through each other."""
    available = dict((name.lower(), runtime_dir + "/" + name) for name in os.listdir(runtime_dir)
                     if name.lower().endswith(".dll"))
    inside = set(name.lower() for name in files)
    wanted = {}
    queue = [(name, data) for name, (data, _) in files.items() if is_program(name)]
    while queue:
        name, data = queue.pop()
        for dll, _ in read_pe(name, data, available).imports():
            low = dll.lower()
            if low in inside or low in wanted or low not in available:
                continue
            with open(available[low], "rb") as handle:
                wanted[low] = handle.read()
            queue.append((low, wanted[low]))
    return wanted


def check_closure(contents, runtime):
    """Every DLL a file imports is in the zip, an API set or a DLL of Windows. Returns those of Windows."""
    inside = set(name.lower() for name in contents)
    system32 = os.path.join(os.environ.get("SystemRoot", ""), "System32") if os.name == "nt" else None
    windows, missing = set(), []
    for name, data in sorted(contents.items()):
        if not is_program(name):
            continue
        for dll, _ in read_pe(name, data, runtime).imports():
            low = dll.lower()
            if low in inside or low.startswith("api-ms-win-") or low.startswith("ext-ms-win-"):
                continue
            if system32 is not None and not os.path.isfile(os.path.join(system32, dll)):
                missing.append(name + " imports " + dll)
            windows.add(low)
    if missing:
        sys.exit("ERROR: " + "; ".join(missing) + ": neither in the zip nor in " + str(system32))
    return sorted(windows)


def write_zip(contents, dates, out_zip):
    """Writes the zip, sorted by name, and returns its bytes."""
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name in sorted(contents, key=lambda item: item.lower()):
            info = zipfile.ZipInfo(name, date_time=dates[name])
            info.create_system = 0
            info.external_attr = 0
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, contents[name], compresslevel=9)
    data = buffer.getvalue()
    os.makedirs(os.path.dirname(os.path.abspath(out_zip)), exist_ok=True)
    with open(out_zip, "wb") as handle:
        handle.write(data)
    with open(out_zip + ".sha256", "w", newline="\n") as handle:
        handle.write(sha256(data) + "  " + os.path.basename(out_zip) + "\n")
    return data


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    desktop_zip, runtime_dir, out_zip = sys.argv[1:4]
    if runtime_dir == "auto":
        runtime_dir = find_runtime()
    runtime_dir = runtime_dir.replace("\\", "/")
    with zipfile.ZipFile(desktop_zip) as desktop:
        files = converter_files(desktop)
    for name, (data, _) in files.items():
        if is_program(name):
            read_pe(name, data)
    runtime = runtime_files(files, runtime_dir)
    if not runtime:
        sys.exit("ERROR: the files import no DLL of " + runtime_dir + "; is it the Visual C++ runtime?")
    contents = dict((name, data) for name, (data, _) in files.items())
    dates = dict((name, date) for name, (_, date) in files.items())
    for dll, data in runtime.items():
        contents[dll] = data
        dates[dll] = files["x2t.exe"][1]
    windows = check_closure(contents, runtime)
    data = write_zip(contents, dates, out_zip)

    print("Visual C++ runtime: " + runtime_dir)
    print("| file | from | machine | version | size | sha256 |")
    print("|---|---|---|---|---|---|")
    for name in sorted(contents, key=lambda item: item.lower()):
        origin = "runtime" if name in runtime else FOLDER
        machine, version = "", ""
        if is_program(name):
            pe = read_pe(name, contents[name], runtime)
            machine, version = pe.hybrid() or pe.machine, pe.file_version() or ""
        print("| %s | %s | %s | %s | %d | %s |" % (name, origin, machine, version, len(contents[name]),
                                                   sha256(contents[name])))
    print()
    print("DLLs of Windows the files import: " + " ".join(windows))
    print("x2t.exe: version %s, sha256 %s" % (read_pe("x2t.exe", contents["x2t.exe"]).file_version(),
                                             sha256(contents["x2t.exe"])))
    print("OK: %s, %d files (%d of the runtime: %s), %d bytes, sha256 %s (zlib %s)"
          % (os.path.basename(out_zip), len(contents), len(runtime), " ".join(sorted(runtime)), len(data),
             sha256(data), zlib.ZLIB_RUNTIME_VERSION))


if __name__ == "__main__":
    main()
