#!/usr/bin/env python3
"""Finds Visual Studio and the MSVC toolset x2t is built with, and enters its environment.

The official x2t.exe was built with the toolset v142 of Visual Studio 2019
(MSVC 14.29, compiler 19.29.30159; see its Rich header). build_tools expects
Visual Studio 2019 in its own folder; the runners have Visual Studio 2022 with
v142 as a component. So this picks the toolset by its version, wherever it is:
  1. the newest toolset whose version starts with X2T_MSVC (default 14.29),
  2. or the newest toolset of any version; the build goes on and says so.

It writes WORK/vcvars/vcvarsall.bat, which calls the real vcvarsall.bat with
that version. build_tools and b2 are told that this folder is the one of
Visual Studio, so everything that asks for the compiler gets the same one.
The batch file does nothing when the environment is already the right one.

Usage: msvc.py WORK              reports what it found and writes the batch file
       msvc.py WORK COMMAND...   runs COMMAND inside the environment
Environment:
  X2T_MSVC   the toolset version to look for, as a prefix (default 14.29)
"""

import json
import os
import subprocess
import sys

WANTED = "14.29"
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


def write_wrapper(work, folder, toolset):
    """Writes the vcvarsall.bat that build_tools and b2 call, and returns its folder."""
    real = (folder + "/VC/Auxiliary/Build/vcvarsall.bat").replace("/", "\\")
    if not os.path.isfile(real):
        sys.exit("ERROR: " + real + " does not exist")
    wrapper_dir = work + "/vcvars"
    os.makedirs(wrapper_dir, exist_ok=True)
    lines = ["@echo off",
             "rem Written by x2t-build/windows/msvc.py: the environment of MSVC " + toolset + " for x64.",
             "if \"%" + READY + "%\"==\"" + toolset + "\" exit /b 0",
             "rem vcvarsall.bat would otherwise start PowerShell to send usage data.",
             "set VSCMD_SKIP_SENDTELEMETRY=1",
             "call \"" + real + "\" x64 -vcvars_ver=" + toolset,
             "if errorlevel 1 exit /b 1",
             "set " + READY + "=" + toolset]
    with open(wrapper_dir + "/vcvarsall.bat", "w", newline="\r\n") as handle:
        handle.write("\n".join(lines) + "\n")
    with open(wrapper_dir + "/toolset.txt", "w") as handle:
        handle.write(toolset + "\n")
    return wrapper_dir


def wrapper_dir(work):
    """The folder of the batch file, written on first use."""
    path = work + "/vcvars"
    if os.path.isfile(path + "/vcvarsall.bat"):
        return path
    folder, toolset, why = pick(work)
    print("MSVC: " + toolset + ", " + why)
    return write_wrapper(work, folder, toolset)


def enter(work):
    """Puts the variables of the toolset into the environment of this process.

    It also puts the compiler folder ahead of the rest of PATH: under Git Bash
    "link" would otherwise be the link of coreutils.
    """
    folder = wrapper_dir(work)
    with open(folder + "/toolset.txt") as handle:
        toolset = handle.read().strip()
    if os.environ.get(READY) == toolset:
        return toolset
    batch = (folder + "/vcvarsall.bat").replace("/", "\\")
    out = subprocess.check_output('"' + batch + '" && set', shell=True)
    for line in out.decode("oem", "replace").splitlines():
        name, mark, value = line.partition("=")
        if mark and name and not name.startswith("="):
            os.environ[name] = value
    if os.environ.get(READY) != toolset or not os.environ.get("VCToolsVersion", "").startswith(toolset):
        sys.exit("ERROR: vcvarsall.bat did not give the environment of MSVC " + toolset
                 + " (VCToolsVersion is " + os.environ.get("VCToolsVersion", "not set") + ")")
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
    folder, toolset, why = pick(work)
    print("MSVC: " + toolset + ", " + why)
    write_wrapper(work, folder, toolset)
    enter(work)
    report()


if __name__ == "__main__":
    main()
