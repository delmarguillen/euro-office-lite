# Own x2t build (Linux x64)

Builds x2t from `ONLYOFFICE/core` at tag `v10.0.0.169` (the x2t the app ships),
with a small patch series on top: ODF fixes ported from `Euro-Office/core` and a
fix of our own for fields. The official binaries are not rebuilt by anyone else
with these fixes, so we compile them ourselves.

This folder is everything the build needs besides the upstream sources. The app
is not touched: nothing here is used by `npm` or by Tauri.

## Patches

`patches/` is a `git format-patch` series for `git am` on `v10.0.0.169`
(`76af764f`). Each patch names where it comes from in an `Origin:` trailer.

| # | Origin | What it does |
|---|---|---|
| 0001 | Euro-Office/core#327 `306443a10` | DOCX → ODT: convert each section's headers and footers once |
| 0002 | Euro-Office/core#368 `642d9d43b` | DOCX → ODT: keep sections that have a header and a footer (page size, margins, headers, footers) |
| 0003 | Euro-Office/core#335 `c58deb308` | DOCX → ODT: a continuous section break does not start a page |
| 0004 | Euro-Office/core#431 `4151d4753` | ODS → XLSX: keep percentage formats such as `0.0%` |
| 0005 | Euro-Office/core#141 `94b5d284c` | ODS ↔ XLSX: keep currency symbols |
| 0006 | Euro-Office/core#458 `b61f03257` | XLSX → ODS: find the currency token without a regex |
| 0007 | Euro-Office/core#275 `59686b78d` | ODS → XLSX: exact match of the scientific format |
| 0008 | Euro-Office/core#300 `4e9e9cda8` | ODS → XLSX: keep `number:fill-character` |
| 0009 | Euro-Office/core#430 `415e00dd3` | ODS → XLSX: find data styles in the automatic styles of `styles.xml` |
| 0010 | Euro-Office/core#429 `1e550dc92` | ODS → XLSX: keep the number part of formats with a text part |
| 0011 | Euro-Office/core#447 `11f9aa177` | ODS → XLSX: red and cyan number format colours |
| 0012 | own | DOCX → ODT: a field result in the run of the field separator goes inside the field element |

The Euro-Office commits are taken without their tests and build files
(`OdfFile/Test/`, `CMakeLists.txt`, `REUSE.toml`), which only exist there. Two of
them needed a hand: `Backport-Note:` in the patch says what was done. All of them
touch `OdfFile/` only, which is linked statically into the `x2t` executable.

`tests/test_page_field.py X2T_DIR` is the test of patch 0012: it fails with the
official x2t and passes with the patched one.

## Build

The build is the one of ONLYOFFICE `build_tools`, restricted to what x2t links,
with the toolchain of the official Linux packages: an Ubuntu 16.04 sysroot
(gcc 5.4, glibc 2.23), qmake of Qt 5.9.9 and V8 8.9 built from source.

```
x2t-build/fetch-sources.sh WORK            # core + patches, build_tools, sysroot, Qt, CMake, Python
python3 x2t-build/build_x2t.py WORK thirdparty v8 core
x2t-build/package.sh WORK OUT [OFFICIAL]   # x2t, its 17 libraries, ICU; laid out like the official zip
x2t-build/verify.sh OUT OFFICIAL REPORT    # version, PAGE test, ODF round trip against the official x2t
```

- `fetch-sources.sh` takes the sysroot and qmake from the packages ONLYOFFICE
  publishes for `build_tools` (pinned by sha256). When one of them cannot be
  downloaded it builds the sysroot from the Ubuntu archive with ONLYOFFICE's
  own recipe (`make-sysroot.sh`, needs `debootstrap` and root) or uses the qmake
  of the host (`qt5-qmake`, `qtbase5-dev-tools`), and says so in its log.
- `build_x2t.py` runs the modules of `build_tools` for boost, ICU, OpenSSL, V8 and
  the sources that core compiles itself (libxml2, gumbo, katana, md4c, libetonyek,
  harfbuzz, hyphen, brotli, libheif, socket.io), then qmake and make for 31 of
  the projects of the `core` module: the 17 shared libraries x2t loads, the 13
  static ones and x2t. It pins `depot_tools`, which `build_tools` takes at its
  head: see the comments in the script.
- After a change in `OdfFile/` only two projects need a rebuild:
  `X2T_PROJECTS="OdfFormatLib X2tConverter" python3 x2t-build/build_x2t.py WORK core`.
- The host needs `build-essential git curl perl p7zip-full zstd autoconf libtool
  pkg-config python3`. Ubuntu 24.04 x64 is what the official build uses and what
  this was tried on.

## Workflow

`.github/workflows/build-x2t-linux.yml` (manual, publishes nothing) runs the
steps above in two jobs and measures time, memory and disk in each:
`thirdparty` builds and packs the third-party libraries and V8 and keeps the
pack in the Actions cache; `core` builds core and x2t, packages and verifies.
Artifacts: `x2t-own-linux-x64` (the zip), `x2t-logs-thirdparty` and
`x2t-logs-core` (logs, `stages.csv`, `monitor.csv`, `summary.md`, `report.md`).
`ci/` holds the helpers of the workflow.

## What the first run showed (2026-12-02)

Run 46926556717 of the public repository, `ubuntu-24.04`, 4 vCPU, 16 GB:

| Job | Time | Peak memory | Disk written |
|---|---|---|---|
| `thirdparty`, cold | 48 min of build steps (V8 40 min, the rest 7 min), 53 min in all | 5.3 GB | 24 GB, 19 GB of them V8 |
| `core` | 18 min of build steps (core 16 min), 20 min in all | 8.3 GB | 5 GB |

The pack kept in the cache is 248 MB.

- The build is the official one. Without the patches it gives an `x2t` that is
  byte for byte the official one once the `.comment` section of GCC is removed
  (`objcopy --remove-section .comment`), and so are 14 of the 17 libraries,
  `libdoctrenderer.so` with its V8 among them. `libgraphics.so` differs because
  `build_tools` takes the hyphen library at its head.
- So the patched `x2t` is the official one plus the patches, and it can replace
  the executable in the official zip: the ODF round trip gives the same result
  with our libraries and with the official ones.
- Linking the patched `x2t` against the official libraries gives the same
  executable as linking it against ours: V8 does not have to be built to get it.

## Licence

x2t is AGPL-3.0 (ONLYOFFICE, with changes by Euro-Office contributors). The
patches and these scripts are what is needed to rebuild the binary we would
ship, and are published with it.
