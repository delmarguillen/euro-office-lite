#!/usr/bin/env python3
"""Builds x2t, and the libraries it loads, with ONLYOFFICE build_tools.

build_tools has no target for x2t alone: make.py builds every third-party
library and every project of the module. This driver runs the same build_tools
code (same sysroot, same qmake options), but only for what x2t links.

Usage: build_x2t.py WORK STAGE...
  WORK   folder with build_tools/ and core/ (see fetch-sources.sh)
  STAGE  thirdparty  boost, ICU, OpenSSL and the sources other projects compile
         v8          V8 8.9 from source (depot_tools, gn, ninja)
         core        the core projects, up to x2t
Environment:
  X2T_SYSROOT=0   build with the compilers of the host instead of the Ubuntu
                  16.04 sysroot of the official builds
  X2T_PROJECTS    build only the core projects whose path holds one of these
                  words, e.g. "OdfFormatLib X2tConverter" after a change in OdfFile/
"""

import os
import subprocess
import sys

VERSION = "10.0.0"
BUILD = "169"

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


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    work = os.path.abspath(sys.argv[1])
    stages = sys.argv[2:]
    unknown = [s for s in stages if s not in ("thirdparty", "v8", "core")]
    if unknown:
        sys.exit("unknown stage: " + " ".join(unknown))
    build_tools = work + "/build_tools"
    use_sysroot = os.environ.get("X2T_SYSROOT", "1") != "0"
    qt_dir = build_tools + "/tools/linux/" + ("qt_build/Qt-5.9.9" if use_sysroot else "system_qt")

    # build_tools reads its options from the 'config' file that configure.py writes,
    # and resolves ./sln.json and ../core from its own folder.
    os.chdir(build_tools)
    subprocess.check_call([sys.executable, "configure.py",
                           "--update", "0", "--clean", "0",
                           "--module", "core", "--platform", "linux_64",
                           "--sysroot", "1" if use_sysroot else "0",
                           "--qt-dir", qt_dir])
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
        import qmake
        only = os.environ.get("X2T_PROJECTS", "").split()
        for project in PROJECTS:
            if only and not any(word in project for word in only):
                continue
            print("------------------------------------------", flush=True)
            print("PROJECT: " + project, flush=True)
            print("------------------------------------------", flush=True)
            if project.endswith("X2tConverter.pro"):
                # The makefile of x2t does not depend on the static libraries: without
                # this, x2t is not linked again when only one of them has changed.
                x2t = work + "/core/build/bin/linux_64/x2t"
                if os.path.isfile(x2t):
                    os.remove(x2t)
            qmake.make("linux_64", work + "/" + project)


if __name__ == "__main__":
    main()
