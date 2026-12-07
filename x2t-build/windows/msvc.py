#!/usr/bin/env python3
"""Finds Visual Studio and the MSVC toolset x2t is built with, and enters its environment.

The official x2t.exe was built with the toolset v142 of Visual Studio 2019
(MSVC 14.29, compiler 19.29.30159; see its Rich header). build_tools expects
Visual Studio 2019 in its own folder; the runners have Visual Studio 2022 with
v142 as a component. So this picks the toolset by its version, wherever it is:
  1. the newest toolset whose version starts with X2T_MSVC (default 14.29),
  2. or the newest toolset of any version; the build goes on and says so.

The Windows SDK is picked too. Its headers hold code that ends up inside
x2t.exe (wmemcmp, for one), so another SDK gives another x2t.exe. The Rich
header of the official one records the build of the SDK import libraries it
was linked against: 27412. So this takes:
  1. the SDK X2T_WINSDK, when that variable is set and the SDK is installed,
  2. or the newest SDK whose import libraries are of that build,
  3. or the newest SDK installed; the build goes on and says so.

It writes WORK/vcvars/vcvarsall.bat, which calls the real vcvarsall.bat with
those versions. build_tools and b2 are told that this folder is the one of
Visual Studio, so everything that asks for the compiler gets the same one.
The batch file does nothing when the environment is already the right one.

Usage: msvc.py WORK              reports what it found and writes the batch file
       msvc.py WORK COMMAND...   runs COMMAND inside the environment
Environment:
  X2T_MSVC     the toolset version to look for, as a prefix (default 14.29)
  X2T_WINSDK   the Windows SDK version to take, such as 10.0.19041.0 (default: see above)
"""

import json
import os
import struct
import subprocess
import sys

WANTED = "14.29"
# The build of the SDK import libraries the official x2t.exe records in its Rich header.
OFFICIAL_SDK_LIBRARIES = 27412
READY = "X2T_MSVC_READY"
VC_COMPONENT = "Microsoft.VisualStudio.Component.VC.Tools.x86.x64"


def vswhere(work):
    """The vswhere of the Visual Studio installer, or the one build_tools carries."""
    candidates = [os.environ.get("ProgramFiles(x86)", "") + "/Microsoft Visual Studio/Installer/vswhere.exe",
                  work + "/build_tools/tools/win/vswhere/vswhere.exe"]
    for path in candidates:
        if os.path.isfile(path):
            return path
    sys.exit("ERROR: vswhere.exe not found in " + " or ".join(candidates))


def installations(work):
    """Every Visual Studio that has the C++ tools: (name, version, folder)."""
    out = subprocess.check_output([vswhere(work), "-products", "*", "-requires", VC_COMPONENT,
                                   "-format", "json", "-utf8"])
    found = json.loads(out.decode("utf-8", "replace"))
    return [(item.get("displayName", "Visual Studio"), item.get("installationVersion", "?"),
             item["installationPath"].replace("\\", "/")) for item in found]


def version_key(version):
    return [int(part) if part.isdigit() else 0 for part in version.split(".")]


def toolsets(folder):
    """The MSVC versions of one Visual Studio that have an x64 compiler, oldest first."""
    root = folder + "/VC/Tools/MSVC"
    if not os.path.isdir(root):
        return []
    found = [name for name in os.listdir(root) if os.path.isfile(root + "/" + name + "/bin/Hostx64/x64/cl.exe")]
    return sorted(found, key=version_key)


def pick(work):
    """Returns (Visual Studio folder, toolset version, why) and prints what is installed."""
    wanted = os.environ.get("X2T_MSVC", WANTED)
    exact, newest = None, None
    for name, version, folder in installations(work):
        available = toolsets(folder)
        print("  " + name + " " + version + " in " + folder + ": MSVC " + (", ".join(available) or "none"))
        for toolset in available:
            if newest is None or version_key(toolset) > version_key(newest[1]):
                newest = (folder, toolset)
            is_wanted = toolset.startswith(wanted + ".") or toolset == wanted
            if is_wanted and (exact is None or version_key(toolset) > version_key(exact[1])):
                exact = (folder, toolset)
    if exact:
        return exact + ("the toolset " + wanted + " of the official x2t.exe",)
    if newest:
        return newest + ("the newest one: there is no toolset " + wanted,)
    sys.exit("ERROR: no Visual Studio with an x64 C++ compiler was found")


def kits_folder():
    """The folder of the Windows 10 and 11 SDKs: from the registry, or its usual place."""
    usual = os.environ.get("ProgramFiles(x86)", "").replace("\\", "/") + "/Windows Kits/10"
    try:
        import winreg
        access = winreg.KEY_READ | winreg.KEY_WOW64_32KEY
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows Kits\\Installed Roots",
                            0, access) as key:
            return winreg.QueryValueEx(key, "KitsRoot10")[0].replace("\\", "/").rstrip("/")
    except (ImportError, OSError):
        return usual


def is_complete_sdk(kits, version):
    """An SDK the x64 build can use: Windows and C runtime headers and libraries."""
    needed = ["/Include/" + version + "/um/winsdkver.h", "/Include/" + version + "/ucrt/corecrt.h",
              "/Lib/" + version + "/um/x64/kernel32.lib", "/Lib/" + version + "/ucrt/x64/ucrt.lib"]
    return all(os.path.isfile(kits + path) for path in needed)


def windows_sdks(kits):
    """The versions of the complete Windows SDKs, oldest first."""
    if not os.path.isdir(kits + "/Include"):
        return []
    found = [name for name in os.listdir(kits + "/Include") if is_complete_sdk(kits, name)]
    return sorted(found, key=version_key)


def library_build(path):
    """The build number of the tool that made an import library, or 0.

    The objects of a library carry it in the symbol @comp.id, and the linker
    copies it into the Rich header of what it links.
    """
    with open(path, "rb") as handle:
        handle.seek(8)
        while True:
            header = handle.read(60)
            if len(header) < 60:
                return 0
            digits = header[48:58].decode("ascii", "replace").strip()
            if not digits.isdigit():
                return 0
            size = int(digits)
            body = handle.read(size + (size & 1))[:size]
            # An object for x64 starts with its machine type; the other members do not.
            if len(body) < 20 or struct.unpack_from("<H", body, 0)[0] != 0x8664:
                continue
            symbols, count = struct.unpack_from("<II", body, 8)
            for index in range(count):
                entry = body[symbols + 18 * index:symbols + 18 * index + 18]
                if len(entry) == 18 and entry[:8] == b"@comp.id":
                    return struct.unpack_from("<I", entry, 8)[0] & 0xFFFF


def pick_sdk():
    """Returns (Windows SDK version, why) and prints the SDKs that are installed."""
    wanted = os.environ.get("X2T_WINSDK", "")
    kits = kits_folder()
    available = windows_sdks(kits)
    if not available:
        sys.exit("ERROR: no complete Windows SDK in " + kits)
    official = None
    for version in available:
        build = library_build(kits + "/Lib/" + version + "/um/x64/kernel32.lib")
        print("  Windows SDK " + version + " in " + kits + ": import libraries of build " + str(build))
        if build == OFFICIAL_SDK_LIBRARIES:
            official = version
    if wanted in available:
        return wanted, "asked for with X2T_WINSDK"
    if official:
        return official, "its import libraries are of the build of the official x2t.exe"
    return available[-1], "the newest one: no Windows SDK has import libraries of build %d" % OFFICIAL_SDK_LIBRARIES


def write_wrapper(work, folder, toolset, sdk):
    """Writes the vcvarsall.bat that build_tools and b2 call, and returns its folder."""
    real = (folder + "/VC/Auxiliary/Build/vcvarsall.bat").replace("/", "\\")
    if not os.path.isfile(real):
        sys.exit("ERROR: " + real + " does not exist")
    wrapper_dir = work + "/vcvars"
    os.makedirs(wrapper_dir, exist_ok=True)
    mark = toolset + "/" + sdk
    lines = ["@echo off",
             "rem Written by x2t-build/windows/msvc.py: MSVC " + toolset + " and the Windows SDK " + sdk + " for x64.",
             "if \"%" + READY + "%\"==\"" + mark + "\" exit /b 0",
             "rem vcvarsall.bat would otherwise start PowerShell to send usage data.",
             "set VSCMD_SKIP_SENDTELEMETRY=1",
             "call \"" + real + "\" x64 " + sdk + " -vcvars_ver=" + toolset,
             "if errorlevel 1 exit /b 1",
             "set " + READY + "=" + mark]
    with open(wrapper_dir + "/vcvarsall.bat", "w", newline="\r\n") as handle:
        handle.write("\n".join(lines) + "\n")
    with open(wrapper_dir + "/toolset.txt", "w") as handle:
        handle.write(mark + "\n")
    return wrapper_dir


def choose(work):
    """Picks the toolset and the SDK, says which and why, and writes the batch file."""
    folder, toolset, why = pick(work)
    print("MSVC: " + toolset + ", " + why)
    sdk, why_sdk = pick_sdk()
    print("Windows SDK: " + sdk + ", " + why_sdk)
    return write_wrapper(work, folder, toolset, sdk)


def wrapper_dir(work):
    """The folder of the batch file, written on first use."""
    path = work + "/vcvars"
    if os.path.isfile(path + "/vcvarsall.bat"):
        return path
    return choose(work)


def use_runtime_headers_of(sdk):
    """Makes the C runtime (UCRT) of the environment the one of the SDK.

    vcvarsall.bat picks the two apart and can leave the newest UCRT. Its
    version is a folder name in INCLUDE, LIB and PATH.
    """
    other = os.environ.get("UCRTVersion", "")
    if other in ("", sdk):
        return
    print("UCRT: vcvarsall.bat gave " + other + "; taking " + sdk + ", as the Windows SDK")
    for name in ("INCLUDE", "LIB", "LIBPATH", "PATH"):
        os.environ[name] = os.environ.get(name, "").replace("\\" + other + "\\", "\\" + sdk + "\\")
    os.environ["UCRTVersion"] = sdk


def enter(work):
    """Puts the variables of the toolset into the environment of this process.

    It also puts the compiler folder ahead of the rest of PATH: under Git Bash
    "link" would otherwise be the link of coreutils.
    """
    folder = wrapper_dir(work)
    with open(folder + "/toolset.txt") as handle:
        mark = handle.read().strip()
    toolset, sdk = mark.split("/")
    if os.environ.get(READY) == mark:
        return toolset
    batch = (folder + "/vcvarsall.bat").replace("/", "\\")
    out = subprocess.check_output('"' + batch + '" && set', shell=True)
    for line in out.decode("oem", "replace").splitlines():
        name, sign, value = line.partition("=")
        if sign and name and not name.startswith("="):
            os.environ[name] = value
    if os.environ.get(READY) != mark or not os.environ.get("VCToolsVersion", "").startswith(toolset):
        sys.exit("ERROR: vcvarsall.bat did not give the environment of MSVC " + toolset
                 + " (VCToolsVersion is " + os.environ.get("VCToolsVersion", "not set") + ")")
    if os.environ.get("WindowsSDKVersion", "").rstrip("\\") != sdk:
        sys.exit("ERROR: vcvarsall.bat did not give the Windows SDK " + sdk
                 + " (WindowsSDKVersion is " + os.environ.get("WindowsSDKVersion", "not set") + ")")
    use_runtime_headers_of(sdk)
    return toolset


def report():
    """One line per tool the build uses, with its version."""
    banner = subprocess.run("cl", shell=True, capture_output=True, text=True).stderr.splitlines()
    print("cl: " + (banner[0] if banner else "not found"))
    banner = subprocess.run("link", shell=True, capture_output=True, text=True).stdout.splitlines()
    print("link: " + (banner[0] if banner else "not found"))
    banner = subprocess.run("lib", shell=True, capture_output=True, text=True).stdout.splitlines()
    print("lib: " + (banner[0] if banner else "not found"))
    for name in ("VSINSTALLDIR", "VisualStudioVersion", "VCToolsVersion", "VCToolsRedistDir",
                 "WindowsSDKVersion", "UCRTVersion", "VSCMD_ARG_TGT_ARCH", "VSCMD_ARG_HOST_ARCH"):
        print(name + ": " + os.environ.get(name, "not set"))
    library = os.environ.get("WindowsSdkDir", "") + "Lib/" + os.environ.get("WindowsSDKVersion", "") + "um/x64/kernel32.lib"
    build = library_build(library) if os.path.isfile(library) else 0
    same = "the same" if build == OFFICIAL_SDK_LIBRARIES else "NOT the same"
    print("SDK import libraries: build %d; the official x2t.exe has build %d: %s" % (build, OFFICIAL_SDK_LIBRARIES, same))


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    if os.name != "nt":
        sys.exit("ERROR: msvc.py needs Windows")
    work = os.path.abspath(sys.argv[1]).replace("\\", "/")
    if len(sys.argv) > 2:
        enter(work)
        # What was printed so far has to come before the output of the command.
        sys.stdout.flush()
        sys.exit(subprocess.call(sys.argv[2:]))
    choose(work)
    enter(work)
    report()


if __name__ == "__main__":
    main()
