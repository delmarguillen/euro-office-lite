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

X2T_PLATFORM=win_arm64 builds for arm64 on the x64 host, as build_tools does
("vcvarsall.bat x64_arm64"). The toolset then needs its compiler for arm64 too
(bin/Hostx64/arm64), and the SDK its arm64 libraries. This process keeps the
tools of the host: boost builds its b2 with them before it asks for arm64.
When build_tools or b2 call the batch file with an arm64 build (x64_arm64,
x86_arm64, amd64_arm64 or arm64), it turns that environment into the one of
vcvarsall.bat x64_arm64, taken once from a clean environment and written to
WORK/vcvars/to-arm64.bat. Calling vcvarsall.bat a second time over the first
would leave the x64 folders in PATH, INCLUDE and LIB.

Usage: msvc.py WORK              reports what it found and writes the batch file
       msvc.py WORK COMMAND...   runs COMMAND inside the environment
Environment:
  X2T_PLATFORM win_64 (default) or win_arm64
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
# What each platform builds for, on an x64 host.
TARGETS = {"win_64": "x64", "win_arm64": "arm64"}
# How vcvarsall.bat names the build of each target.
VCVARS_ARCH = {"x64": "x64", "arm64": "x64_arm64"}
# The names build_tools and b2 give an arm64 build when they call vcvarsall.bat.
ARM64_NAMES = ("x64_arm64", "amd64_arm64", "x86_arm64", "arm64")
# The machine type of an object file for each target.
MACHINE_TYPES = {"x64": 0x8664, "arm64": 0xAA64}
# The folder of the batch files of the environment this process has entered.
ENTERED = {}


def target():
    """x64 or arm64: what X2T_PLATFORM builds for."""
    platform = os.environ.get("X2T_PLATFORM", "win_64")
    if platform not in TARGETS:
        sys.exit("ERROR: msvc.py builds for " + " or ".join(TARGETS) + ", not for " + platform)
    return TARGETS[platform]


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


def compilers(root, name):
    """The targets of one MSVC version that have a compiler for this x64 host."""
    return [arch for arch in ("x64", "arm64") if os.path.isfile(root + "/" + name + "/bin/Hostx64/" + arch + "/cl.exe")]


def toolsets(folder, wanted_target="x64"):
    """The MSVC versions of one Visual Studio that have the compilers of the build, oldest first.

    The build needs the x64 compiler for the host, and the one of its target.
    """
    root = folder + "/VC/Tools/MSVC"
    if not os.path.isdir(root):
        return []
    found = [name for name in os.listdir(root)
             if "x64" in compilers(root, name) and wanted_target in compilers(root, name)]
    return sorted(found, key=version_key)


def all_toolsets(folder):
    """Every MSVC version of one Visual Studio, with the targets it has a compiler for."""
    root = folder + "/VC/Tools/MSVC"
    if not os.path.isdir(root):
        return "none"
    names = sorted(os.listdir(root), key=version_key)
    return ", ".join(name + " (" + (" ".join(compilers(root, name)) or "no compiler for an x64 host") + ")"
                     for name in names) or "none"


def pick(work):
    """Returns (Visual Studio folder, toolset version, why) and prints what is installed."""
    wanted = os.environ.get("X2T_MSVC", WANTED)
    exact, newest = None, None
    for name, version, folder in installations(work):
        available = toolsets(folder, target())
        print("  " + name + " " + version + " in " + folder + ": MSVC " + all_toolsets(folder))
        for toolset in available:
            if newest is None or version_key(toolset) > version_key(newest[1]):
                newest = (folder, toolset)
            is_wanted = toolset.startswith(wanted + ".") or toolset == wanted
            if is_wanted and (exact is None or version_key(toolset) > version_key(exact[1])):
                exact = (folder, toolset)
    if exact:
        return exact + ("the toolset " + wanted + " of the official x2t.exe",)
    if newest:
        return newest + ("the newest one: there is no toolset " + wanted + " with a compiler for " + target(),)
    sys.exit("ERROR: no Visual Studio with C++ compilers for x64 and " + target() + " was found")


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


def is_complete_sdk(kits, version, wanted_target="x64"):
    """An SDK the build can use: Windows and C runtime headers, and libraries for
    the host (x64) and for the target."""
    needed = ["/Include/" + version + "/um/winsdkver.h", "/Include/" + version + "/ucrt/corecrt.h"]
    for arch in sorted(set(["x64", wanted_target])):
        needed += ["/Lib/" + version + "/um/" + arch + "/kernel32.lib", "/Lib/" + version + "/ucrt/" + arch + "/ucrt.lib"]
    return all(os.path.isfile(kits + path) for path in needed)


def windows_sdks(kits, wanted_target="x64"):
    """The versions of the complete Windows SDKs, oldest first."""
    if not os.path.isdir(kits + "/Include"):
        return []
    found = [name for name in os.listdir(kits + "/Include") if is_complete_sdk(kits, name, wanted_target)]
    return sorted(found, key=version_key)


def sdk_library_folders(kits, version):
    """The targets an SDK has Windows libraries for, such as "arm64 x64 x86"."""
    folder = kits + "/Lib/" + version + "/um"
    return " ".join(sorted(os.listdir(folder))) if os.path.isdir(folder) else "none"


def library_build(path, machine=MACHINE_TYPES["x64"]):
    """The build number of the tool that made an import library, or 0.

    The objects of a library carry it in the symbol @comp.id, and the linker
    copies it into the Rich header of what it links. Only the objects for the
    machine (x64 by default) are read.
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
            # An object starts with its machine type; the other members do not.
            if len(body) < 20 or struct.unpack_from("<H", body, 0)[0] != machine:
                continue
            symbols, count = struct.unpack_from("<II", body, 8)
            for index in range(count):
                entry = body[symbols + 18 * index:symbols + 18 * index + 18]
                if len(entry) == 18 and entry[:8] == b"@comp.id":
                    return struct.unpack_from("<I", entry, 8)[0] & 0xFFFF


def pick_sdk():
    """Returns (Windows SDK version, why) and prints the SDKs that are installed."""
    wanted = os.environ.get("X2T_WINSDK", "")
    arch = target()
    kits = kits_folder()
    if os.path.isdir(kits + "/Include"):
        for version in sorted(os.listdir(kits + "/Include"), key=version_key):
            print("  Libraries of the Windows SDK " + version + " for: " + sdk_library_folders(kits, version))
    available = windows_sdks(kits, arch)
    if not available:
        sys.exit("ERROR: no Windows SDK in " + kits + " is complete for x64 and " + arch)
    official = None
    for version in available:
        build = library_build(kits + "/Lib/" + version + "/um/" + arch + "/kernel32.lib", MACHINE_TYPES[arch])
        print("  Windows SDK " + version + " in " + kits + ": import libraries of build " + str(build))
        if build == OFFICIAL_SDK_LIBRARIES:
            official = version
    if wanted in available:
        return wanted, "asked for with X2T_WINSDK"
    if official:
        return official, "its import libraries are of the build of the official x2t.exe"
    return available[-1], "the newest one: no Windows SDK has import libraries of build %d" % OFFICIAL_SDK_LIBRARIES


def write_batch(path, lines):
    """cmd reads a batch file in the OEM code page of the console."""
    encoding = "oem" if os.name == "nt" else None
    with open(path, "w", newline="\r\n", encoding=encoding) as handle:
        handle.write("\n".join(lines) + "\n")


def write_wrapper(work, folder, toolset, sdk):
    """Writes the vcvarsall.bat that build_tools and b2 call, and returns its folder."""
    real = (folder + "/VC/Auxiliary/Build/vcvarsall.bat").replace("/", "\\")
    if not os.path.isfile(real):
        sys.exit("ERROR: " + real + " does not exist")
    wrapper_dir = work + "/vcvars"
    os.makedirs(wrapper_dir, exist_ok=True)
    if target() == "arm64":
        return write_cross_wrapper(wrapper_dir, real, toolset, sdk)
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


def environment_after(command):
    """The environment cmd has after COMMAND, from the environment of this process: {NAME: value}."""
    out = subprocess.check_output(command + " && set", shell=True)
    result = {}
    for line in out.decode("oem", "replace").splitlines():
        name, sign, value = line.partition("=")
        if sign and name and not name.startswith("="):
            result[name] = value
    return result


def batch_value(name, value):
    """A line of a batch file that sets the variable to the value as it is."""
    if '"' in value or "\n" in value:
        sys.exit("ERROR: the value of " + name + " cannot be written to a batch file: " + value)
    # In a batch file % starts a variable; %% is a %.
    return 'set "' + name + "=" + value.replace("%", "%%") + '"'


def write_switch(wrapper_dir, host, cross, toolset):
    """Writes to-arm64.bat: the changes that turn the environment HOST into CROSS."""
    upper = dict((name.upper(), name) for name in cross)
    lines = ["@echo off",
             "rem Written by x2t-build/windows/msvc.py: turns the environment of MSVC " + toolset
             + " for x64 into the one of vcvarsall.bat x64_arm64."]
    for name in sorted(host):
        if name.upper() not in upper:
            lines.append('set "' + name + '="')
    host_upper = dict((name.upper(), value) for name, value in host.items())
    changed = 0
    for name in sorted(cross):
        if host_upper.get(name.upper()) != cross[name]:
            lines.append(batch_value(name, cross[name]))
            changed += 1
    write_batch(wrapper_dir + "/to-arm64.bat", lines)
    return changed


def write_cross_wrapper(wrapper_dir, real, toolset, sdk):
    """Writes the vcvarsall.bat of win_arm64, which gives x64 or arm64 by its first argument.

    Without an arm64 name it gives the tools of the host, as for win_64. With one
    it gives those for arm64: from a clean environment through the real
    vcvarsall.bat, and from the one of the host through to-arm64.bat.
    """
    if os.environ.get(READY):
        sys.exit("ERROR: msvc.py has to write its batch files from an environment without Visual Studio, and "
                 + READY + " is " + os.environ[READY])
    host_mark, cross_mark = toolset + "/" + sdk + "/x64", toolset + "/" + sdk + "/arm64"
    lines = ["@echo off",
             "rem Written by x2t-build/windows/msvc.py: MSVC " + toolset + " and the Windows SDK " + sdk
             + "; x64 for the host, arm64 with x64_arm64.",
             'set "X2T_WANTS=' + host_mark + '"',
             'for %%a in (' + " ".join(ARM64_NAMES) + ') do if /i "%~1"=="%%a" set "X2T_WANTS=' + cross_mark + '"',
             'if "%' + READY + '%"=="%X2T_WANTS%" exit /b 0',
             'if "%' + READY + '%"=="' + host_mark + '" if "%X2T_WANTS%"=="' + cross_mark + '" goto to_arm64',
             'if not "%' + READY + '%"=="" goto other',
             "rem vcvarsall.bat would otherwise start PowerShell to send usage data.",
             "set VSCMD_SKIP_SENDTELEMETRY=1",
             'if "%X2T_WANTS%"=="' + cross_mark + '" goto fresh_arm64',
             "call \"" + real + "\" " + VCVARS_ARCH["x64"] + " " + sdk + " -vcvars_ver=" + toolset,
             "if errorlevel 1 exit /b 1",
             "set " + READY + "=" + host_mark,
             "exit /b 0",
             ":fresh_arm64",
             "call \"" + real + "\" " + VCVARS_ARCH["arm64"] + " " + sdk + " -vcvars_ver=" + toolset,
             "if errorlevel 1 exit /b 1",
             "set " + READY + "=" + cross_mark,
             "exit /b 0",
             ":to_arm64",
             'call "%~dp0to-arm64.bat"',
             'if not "%' + READY + '%"=="' + cross_mark + '" exit /b 1',
             "exit /b 0",
             ":other",
             "echo ERROR: x2t-build/windows/msvc.py: the environment is the one of %" + READY
             + "%, and %X2T_WANTS% was asked for 1>&2",
             "exit /b 1"]
    write_batch(wrapper_dir + "/vcvarsall.bat", lines)
    batch = (wrapper_dir + "/vcvarsall.bat").replace("/", "\\")
    host = environment_after('"' + batch + '"')
    cross = environment_after('"' + batch + '" x64_arm64')
    use_runtime_headers_of(sdk, cross)
    changed = write_switch(wrapper_dir, host, cross, toolset)
    print("to-arm64.bat: %d variables of the x64 environment change for arm64" % changed)
    with open(wrapper_dir + "/toolset.txt", "w") as handle:
        handle.write(host_mark + "\n")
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


def use_runtime_headers_of(sdk, environment=None):
    """Makes the C runtime (UCRT) of the environment the one of the SDK.

    vcvarsall.bat picks the two apart and can leave the newest UCRT. Its
    version is a folder name in INCLUDE, LIB and PATH. The environment is the
    one of this process, or a dictionary of names and values.
    """
    if environment is None:
        environment = os.environ
    names = dict((name.upper(), name) for name in environment)
    version_name = names.get("UCRTVERSION", "UCRTVersion")
    other = environment.get(version_name, "")
    if other in ("", sdk):
        return
    print("UCRT: vcvarsall.bat gave " + other + "; taking " + sdk + ", as the Windows SDK")
    for name in ("INCLUDE", "LIB", "LIBPATH", "PATH"):
        name = names.get(name)
        if name is not None:
            environment[name] = environment[name].replace("\\" + other + "\\", "\\" + sdk + "\\")
    environment[version_name] = sdk


def enter(work):
    """Puts the variables of the toolset into the environment of this process.

    It also puts the compiler folder ahead of the rest of PATH: under Git Bash
    "link" would otherwise be the link of coreutils.
    """
    folder = wrapper_dir(work)
    ENTERED["folder"] = folder
    with open(folder + "/toolset.txt") as handle:
        mark = handle.read().strip()
    toolset, sdk = mark.split("/")[:2]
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


def banner_of(command, stream="stdout"):
    """The first line a tool prints about itself."""
    done = subprocess.run(command, shell=True, capture_output=True, text=True)
    lines = (done.stderr if stream == "stderr" else done.stdout).splitlines()
    return lines[0] if lines else "not found"


def sdk_line(environment, arch):
    """Which build the import libraries of the SDK of an environment are of."""
    library = (environment.get("WindowsSdkDir", "") + "Lib/" + environment.get("WindowsSDKVersion", "")
               + "um/" + arch + "/kernel32.lib")
    build = library_build(library, MACHINE_TYPES[arch]) if os.path.isfile(library) else 0
    same = "the same" if build == OFFICIAL_SDK_LIBRARIES else "NOT the same"
    return "SDK import libraries: build %d; the official x2t.exe has build %d: %s" % (build, OFFICIAL_SDK_LIBRARIES, same)


def report():
    """One line per tool the build uses, with its version.

    For arm64 the lines of the host tools start with "host"; the others are
    the ones build_tools and b2 get when they ask for x64_arm64.
    """
    host = "host " if target() == "arm64" else ""
    print(host + "cl: " + banner_of("cl", "stderr"))
    print(host + "link: " + banner_of("link"))
    print(host + "lib: " + banner_of("lib"))
    names = ("VSINSTALLDIR", "VisualStudioVersion", "VCToolsVersion", "VCToolsRedistDir",
             "WindowsSDKVersion", "UCRTVersion", "VSCMD_ARG_TGT_ARCH", "VSCMD_ARG_HOST_ARCH")
    for name in names:
        print(host + name + ": " + os.environ.get(name, "not set"))
    print(host + sdk_line(os.environ, "x64"))
    if target() != "arm64":
        return
    batch = '"' + (ENTERED["folder"] + "/vcvarsall.bat").replace("/", "\\") + '" x64_arm64'
    print("cl: " + banner_of(batch + " && cl", "stderr"))
    print("link: " + banner_of(batch + " && link"))
    cross = environment_after(batch)
    cross = dict((name, cross[key]) for key in cross for name in names + ("WindowsSdkDir",) if key.upper() == name.upper())
    for name in names:
        print(name + ": " + cross.get(name, "not set"))
    print(sdk_line(cross, "arm64"))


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
