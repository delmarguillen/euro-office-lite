#!/usr/bin/env python3
"""Builds x2t, and the libraries it loads, with ONLYOFFICE build_tools.

build_tools has no target for x2t alone: make.py builds every third-party
library and every project of the module. This driver runs the same build_tools
code (same sysroot, same qmake options), but only for what x2t links.
On macOS it builds with the Xcode of the host and the qmake of macos/fetch-qmake.sh.
On Windows it builds with the MSVC toolset windows/msvc.py picks and the qmake and
jom of windows/fetch-tools.sh; Windows arm64 is cross-compiled on Windows x64.

Usage: build_x2t.py WORK STAGE...
  WORK   folder with build_tools/ and core/ (see fetch-sources.sh)
  STAGE  the short route, which builds only the x2t executable:
         deps        boost and the ICU headers, all the third-party code x2t compiles with
         x2t         the 13 static libraries and x2t, linked against the shared
                     libraries of the official zip (see use-official-libs.sh)
         the full route, linux_64 only, which builds the 17 shared libraries too:
         thirdparty  boost, ICU, OpenSSL and the sources other projects compile
         v8          V8 8.9 from source (depot_tools, gn, ninja)
         core        the core projects, up to x2t
Environment:
  X2T_PLATFORM    linux_64 (default) or linux_arm64, cross-compiled on an x64 host;
                  mac_64 or mac_arm64, on a Mac of that architecture;
                  win_64, on Windows x64; win_arm64, cross-compiled on Windows x64
  X2T_SYSROOT=0   build with the compilers of the host instead of the Ubuntu
                  16.04 sysroot of the official builds
  X2T_PROJECTS    build only the core projects whose path holds one of these
                  words, e.g. "OdfFormatLib X2tConverter" after a change in OdfFile/
  X2T_MSVC        Windows: the MSVC toolset to build with, as a version prefix
                  (default 14.29, the one of the official x2t.exe; see windows/msvc.py)
  X2T_WINSDK      Windows: the Windows SDK to build with (default: the one whose
                  import libraries the official x2t.exe has; see windows/msvc.py)
  X2T_BREPRO=0    Windows: link x2t.exe without /Brepro, as the official one was.
                  The file then holds the time of the link and is never the same twice.
  X2T_YEAR        Windows: the year in the copyright line of x2t.exe (default 2026,
                  the one of the official x2t.exe)
"""

import filecmp
import os
import shutil
import subprocess
import sys

VERSION = "10.0.0"
BUILD = "169"

PLATFORMS = ("linux_64", "linux_arm64", "mac_64", "mac_arm64", "win_64", "win_arm64")
# The folder of macos/fetch-qmake.sh, inside build_tools/tools/mac.
MAC_QT = "qt/5.15.19"
# The folder of windows/fetch-tools.sh, inside WORK.
WIN_QT = "qt/5.15.2"
# The year of the official x2t.exe 10.0.0.169, as its version resource has it.
WIN_YEAR = "2026"
# The spec build_tools gives the qmake of its own arm64 Qt (tools/win/arm64): the
# one of win32-msvc, plus WIN64 and _WIN64. Our qmake is the one of the host, so
# it is asked for this spec instead of its own default, win32-msvc.
WIN_ARM64_SPEC = "win32-arm64-msvc2017"
HERE = os.path.dirname(os.path.abspath(__file__))
SHORT_STAGES = ("deps", "x2t")
FULL_STAGES = ("thirdparty", "v8", "core")

ICU_URL = "https://github.com/unicode-org/icu.git"
ICU_TAG = "release-74-2"
ICU_COMMIT = "2d029329c82c7792b985024b2bdab5fc7278fbc8"
# The commit of build_tools at v10.0.0.169, as in fetch-sources.sh. Its scripts run here.
BUILD_TOOLS_COMMIT = "3d60b4cc5a9c776a35e7c28fb5ddb73b24960725"

DEPOT_TOOLS_URL = "https://chromium.googlesource.com/chromium/tools/depot_tools.git"
DEPOT_TOOLS_COMMIT = "86011d70c60391310543781d747e06f8010b30aa"  # 2026-09-07

# The 'core' list of build_tools/sln.json, up to x2t. Left out: AllFontsGen,
# allthemesgen, docbuilder, pluginsmanager, ooxml_crypt, hunspell and the tests.
PROJECTS = [
    "core/Common/3dParty/cryptopp/project/cryptopp.pro",
    "core/Common/cfcpp/cfcpp.pro",
    "core/UnicodeConverter/UnicodeConverter.pro",
    "core/Common/kernel.pro",
    "core/Common/Network/network.pro",
    "core/OdfFile/Reader/Converter/StarMath2OOXML/StarMath2OOXML.pro",
    "core/DesktopEditor/graphics/pro/graphics.pro",
    "core/PdfFile/PdfFile.pro",
    "core/DjVuFile/DjVuFile.pro",
    "core/XpsFile/XpsFile.pro",
    "core/OFDFile/OFDFile.pro",
    "core/HtmlFile2/HtmlFile2.pro",
    "core/Fb2File/Fb2File.pro",
    "core/EpubFile/CEpubFile.pro",
    "core/HwpFile/HWPFile.pro",
    "core/Apple/IWork.pro",
    "core/DocxRenderer/DocxRenderer.pro",
    "core/DesktopEditor/doctrenderer/doctrenderer.pro",
    "core/DesktopEditor/xmlsec/src/ooxmlsignature.pro",
    "core/OOXML/Projects/Linux/DocxFormatLib/DocxFormatLib.pro",
    "core/OOXML/Projects/Linux/PPTXFormatLib/PPTXFormatLib.pro",
    "core/OOXML/Projects/Linux/XlsbFormatLib/XlsbFormatLib.pro",
    "core/MsBinaryFile/Projects/DocFormatLib/Linux/DocFormatLib.pro",
    "core/MsBinaryFile/Projects/PPTFormatLib/Linux/PPTFormatLib.pro",
    "core/MsBinaryFile/Projects/XlsFormatLib/Linux/XlsFormatLib.pro",
    "core/MsBinaryFile/Projects/VbaFormatLib/Linux/VbaFormatLib.pro",
    "core/TxtFile/Projects/Linux/TxtXmlFormatLib.pro",
    "core/RtfFile/Projects/Linux/RtfFormatLib.pro",
    "core/OdfFile/Projects/Linux/OdfFormatLib.pro",
    "core/OOXML/Projects/Linux/BinDocument/BinDocument.pro",
    "core/X2tConverter/build/Qt/X2tConverter.pro",
]

# The projects of PROJECTS that end up inside the x2t executable: the static
# libraries and x2t itself. The other 17 are the shared libraries x2t loads.
STATIC_WORDS = ("cryptopp", "cfcpp", "FormatLib", "BinDocument", "X2tConverter")


def is_static(project):
    return any(word in project for word in STATIC_WORDS)


def git_output(folder, *args):
    return subprocess.check_output(["git", "-C", folder] + list(args)).decode().strip()


def check_checkout(folder, commit, name):
    """Stops unless the git checkout in folder is at commit and its files have no local changes.

    Files git does not track (downloads, build output) are not looked at.
    """
    actual = git_output(folder, "rev-parse", "HEAD")
    if actual != commit:
        sys.exit("ERROR: " + name + " is at " + actual + ", expected " + commit)
    changed = git_output(folder, "status", "--porcelain", "--untracked-files=no")
    if changed:
        sys.exit("ERROR: " + name + " has local changes:\n" + changed)


def icu_header_sources(source):
    """The headers 'make install' of ICU copies: the unicode/ folders of common and i18n, by name."""
    headers = {}
    for part in ("common", "i18n"):
        folder = source + "/icu4c/source/" + part + "/unicode"
        for name in sorted(os.listdir(folder)):
            if name.endswith(".h"):
                headers[name] = folder + "/" + name
    return headers


def check_icu_headers(include, headers):
    """Stops unless the folder holds exactly the headers of the checkout, byte for byte."""
    if sorted(os.listdir(include)) != sorted(headers):
        sys.exit("ERROR: " + include + " does not hold the headers of ICU " + ICU_TAG)
    for name in sorted(headers):
        if not filecmp.cmp(headers[name], include + "/" + name, shallow=False):
            sys.exit("ERROR: " + include + "/" + name + " is not the one of ICU " + ICU_TAG)


def install_icu_headers(work, platform):
    """Puts the ICU headers where icu.pri looks for them, without building ICU.

    The ICU libraries themselves come from the official zip. A checkout and
    headers of an earlier run are checked, not taken as they are.
    """
    icu_dir = work + "/core/Common/3dParty/icu"
    include = icu_dir + "/" + platform + "/build/include/unicode"
    if platform.startswith("win"):
        # icu.pri has another place for Windows.
        include = icu_dir + "/" + platform + "/icu/include/unicode"
    source = icu_dir + "/icu-headers"
    if not os.path.isdir(source):
        subprocess.check_call(["git", "clone", "-q", "--depth", "1", "--branch", ICU_TAG, ICU_URL, source])
    check_checkout(source, ICU_COMMIT, "ICU")
    headers = icu_header_sources(source)
    if not os.path.isdir(include):
        os.makedirs(include)
        for name in sorted(headers):
            shutil.copy(headers[name], include + "/" + name)
    check_icu_headers(include, headers)
    print("ICU headers: " + str(len(headers)) + " files of " + ICU_TAG + " (" + ICU_COMMIT + ") in " + include,
          flush=True)


def finish_mac_x2t(x2t):
    """What the official macOS x2t gets after the link, with our own signature.

    qmake leaves one search path for the frameworks, @executable_path/../Frameworks.
    build_tools (mac_correct_rpath_x2t) adds the folder of x2t itself, which is
    where the zip has them. That changes the file, so it is signed again: ad hoc,
    with no certificate and no hardened runtime, which would refuse frameworks
    signed by somebody else.
    """
    subprocess.check_call(["install_name_tool", "-add_rpath", "@executable_path", x2t])
    subprocess.check_call(["codesign", "--force", "--sign", "-", "--identifier", "x2t", x2t])
    subprocess.check_call(["codesign", "--verify", "--strict", "--verbose=2", x2t])


def pin_year(work):
    """Windows: makes the build write the year of the official x2t.exe, whatever the date.

    core/Common/base.pri asks PowerShell for the year and writes it into the
    copyright line of the version resource, so x2t.exe would change every
    January. Nothing else in the build of the core projects runs PowerShell. A
    powershell.cmd that answers with the year goes first in PATH; cmd finds it
    before powershell.exe.
    """
    year = os.environ.get("X2T_YEAR", WIN_YEAR)
    folder = work + "/year"
    os.makedirs(folder, exist_ok=True)
    with open(folder + "/powershell.cmd", "w", newline="\r\n") as handle:
        handle.write("@echo off\nrem Written by x2t-build/build_x2t.py: the year base.pri asks for.\necho " + year + "\n")
    os.environ["PATH"] = folder.replace("/", "\\") + os.pathsep + os.environ["PATH"]
    # The question of base.pri, word for word, and who answers it.
    answer = subprocess.check_output('powershell -NoLogo -NoProfile -Command "(Get-Date).Year"', shell=True)
    first = shutil.which("powershell") or "nothing"
    if answer.decode("ascii", "replace").strip() != year or not first.lower().endswith("powershell.cmd"):
        sys.exit("ERROR: the year of the build could not be set to " + year + ": " + first + " answers " + repr(answer))
    print("Year in the copyright line of x2t.exe: " + year, flush=True)


def enter_msvc(work, platform):
    """Windows: puts the MSVC toolset into the environment of this process.

    Returns the options that tell build_tools where "Visual Studio 2019" is: the
    folder with the vcvarsall.bat of windows/msvc.py, which gives that toolset.
    For win_arm64 this process keeps the tools of the host, and that batch file
    gives the ones for arm64 to build_tools and b2, which ask for x64_arm64.
    """
    sys.path.insert(0, HERE + "/windows")
    os.environ["X2T_PLATFORM"] = platform
    import msvc
    toolset = msvc.enter(work)
    if platform == "win_arm64":
        # qmake reads QMAKESPEC when it is given no -spec, as build_tools does here.
        os.environ["QMAKESPEC"] = WIN_ARM64_SPEC
        print("qmake spec: " + WIN_ARM64_SPEC + " (QMAKESPEC)", flush=True)
    vcvars = msvc.wrapper_dir(work)
    msvc.report()
    # b2 looks for Visual Studio 2019 by itself. This tells it to take the compiler
    # of the environment, and to call our vcvarsall.bat where it wants to set it up.
    user_config = vcvars + "/user-config.jam"
    with open(user_config, "w") as handle:
        handle.write('using msvc : 14.2 : : <setup>"' + vcvars + '/vcvarsall.bat" ;\n')
    os.environ["BOOST_BUILD_USER_CONFIG"] = user_config
    # Every clone keeps the line endings of its repository.
    os.environ["GIT_CONFIG_COUNT"] = "1"
    os.environ["GIT_CONFIG_KEY_0"] = "core.autocrlf"
    os.environ["GIT_CONFIG_VALUE_0"] = "false"
    print("MSVC toolset: " + toolset, flush=True)
    return ["--vs-version", "2019", "--vs-path", vcvars]


def link_reproducibly():
    """Windows: asks the linker for a file that does not hold the time of the link.

    link.exe reads more options from the variable LINK. /Brepro changes the time
    stamps of the headers into a hash of the contents and adds one entry to the
    debug directory; the code and the data are the ones of a link without it.
    """
    if os.environ.get("X2T_BREPRO", "1") == "0":
        os.environ.pop("LINK", None)
        print("x2t.exe is linked without /Brepro", flush=True)
        return
    os.environ["LINK"] = "/Brepro"
    print("x2t.exe is linked with /Brepro", flush=True)


def build_projects(work, platform, projects):
    import qmake
    only = os.environ.get("X2T_PROJECTS", "").split()
    for project in projects:
        if only and not any(word in project for word in only):
            continue
        print("------------------------------------------", flush=True)
        print("PROJECT: " + project, flush=True)
        print("------------------------------------------", flush=True)
        if project.endswith("X2tConverter.pro"):
            # The makefile of x2t does not depend on the static libraries: without
            # this, x2t is not linked again when only one of them has changed.
            x2t = work + "/core/build/bin/" + platform + "/x2t"
            if platform.startswith("win"):
                x2t += ".exe"
                link_reproducibly()
            if os.path.isfile(x2t):
                os.remove(x2t)
        qmake.make(platform, work + "/" + project)
        if project.endswith("X2tConverter.pro") and platform.startswith("mac"):
            finish_mac_x2t(x2t)


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    work = os.path.abspath(sys.argv[1])
    stages = sys.argv[2:]
    unknown = [s for s in stages if s not in SHORT_STAGES + FULL_STAGES]
    if unknown:
        sys.exit("unknown stage: " + " ".join(unknown))
    platform = os.environ.get("X2T_PLATFORM", "linux_64")
    if platform not in PLATFORMS:
        sys.exit("unknown platform: " + platform)
    full = [s for s in stages if s in FULL_STAGES]
    if full and platform != "linux_64":
        sys.exit("the full route (" + " ".join(full) + ") is only set up for linux_64")
    is_mac = platform.startswith("mac")
    is_win = platform.startswith("win")
    if is_win:
        # build_tools reads the Qt version from the folder of Qt, split at "/".
        work = work.replace("\\", "/")
    build_tools = work + "/build_tools"
    # macOS and Windows have no sysroot: the compiler and the SDK are the ones of
    # Xcode and of Visual Studio.
    use_sysroot = not is_mac and not is_win and os.environ.get("X2T_SYSROOT", "1") != "0"
    qt_dir = build_tools + "/tools/linux/" + ("qt_build/Qt-5.9.9" if use_sysroot else "system_qt")
    options = []
    if is_mac:
        qt_dir = build_tools + "/tools/mac/" + MAC_QT
        # build_tools sets bundle_dylibs itself only for the desktop module. It makes
        # the projects link frameworks (-framework NAME), which is what the zip holds.
        options = ["--config", "bundle_dylibs"]
    if is_win:
        qt_dir = work + "/" + WIN_QT
        options = enter_msvc(work, platform)

    check_checkout(build_tools, BUILD_TOOLS_COMMIT, "build_tools")
    # build_tools reads its options from the 'config' file that configure.py writes,
    # and resolves ./sln.json and ../core from its own folder.
    os.chdir(build_tools)
    subprocess.check_call([sys.executable, "configure.py",
                           "--update", "0", "--clean", "0",
                           "--module", "core", "--platform", platform,
                           "--sysroot", "1" if use_sysroot else "0",
                           "--qt-dir", qt_dir] + options)
    for sub in ("", "/core_common", "/core_common/modules", "/core_common/modules/android"):
        sys.path.insert(0, build_tools + "/scripts" + sub)
    # The CMake of fetch-sources.sh, ahead of the one of the host.
    os.environ["PATH"] = work + "/tools/cmake/bin" + os.pathsep + os.environ["PATH"]
    os.environ["PRODUCT_VERSION"] = VERSION
    os.environ["BUILD_NUMBER"] = BUILD

    import base
    import config
    config.parse()
    base.check_python()
    config.parse_defaults()
    base.check_build_version(build_tools)
    base.set_env("BUILD_PLATFORM", config.option("platform"))
    base.configure_common_apps()

    if "deps" in stages:
        import boost
        boost.make()
        install_icu_headers(work, platform)

    if "x2t" in stages:
        if is_win:
            pin_year(work)
        build_projects(work, platform, [p for p in PROJECTS if is_static(p)])

    if "thirdparty" in stages:
        import boost
        import libxml2
        import icu
        import openssl
        import html2
        import iwork
        import md
        import harfbuzz
        import hyphen
        import oo_brotli
        import heif
        import socket_io
        boost.make()
        libxml2.make()
        icu.make()
        openssl.make()
        html2.make()
        iwork.make(False)
        md.make()
        harfbuzz.make()
        hyphen.make()
        oo_brotli.make()
        heif.make()
        socket_io.make()

    if "v8" in stages:
        import v8
        import v8_89
        v8_dir = work + "/core/Common/3dParty/v8_89"
        depot_tools = v8_dir + "/depot_tools"
        # build_tools clones the head of depot_tools and lets it update itself on every
        # call, and pins the Python of depot_tools to 3.8. Since 2026-09-07 (d4e958941)
        # depot_tools runs fetch.py on that Python, and fetch.py needs 3.9. The commit
        # before that change is pinned here, and the self-update is switched off.
        if not os.path.isdir(depot_tools):
            os.makedirs(v8_dir, exist_ok=True)
            subprocess.check_call(["git", "clone", DEPOT_TOOLS_URL, depot_tools])
            subprocess.check_call(["git", "-C", depot_tools, "checkout", "-q", DEPOT_TOOLS_COMMIT])
            os.chdir(v8_dir)
            # build_tools resets the folder when v8.data does not name the version it expects.
            base.writeFile("./v8.data", "v8_version_1")
            v8_89.change_bootstrap()
            os.chdir(build_tools)
        os.environ["DEPOT_TOOLS_UPDATE"] = "0"
        # depot_tools exports its own folder as DEPOT_TOOLS_DIR from the path it was
        # started with. build_tools starts it as ./depot_tools/fetch, and the scripts
        # that then change folder (bootstrap_python3, cipd) no longer find their files.
        os.environ["DEPOT_TOOLS_DIR"] = depot_tools
        # With the update off nothing installs the Python and the tools of depot_tools.
        subprocess.check_call([depot_tools + "/ensure_bootstrap"])
        v8.make()

    if "core" in stages:
        build_projects(work, platform, PROJECTS)


if __name__ == "__main__":
    main()
