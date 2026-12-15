# Own x2t build (Linux, macOS and Windows, x64 and arm64)

Builds x2t from `ONLYOFFICE/core` at tag `v10.0.0.169` (the x2t the app ships),
with a small patch series on top: ODF, PPTX and RTF fixes ported from
`Euro-Office/core` and fixes of our own. The official binaries are not rebuilt by anyone else
with these fixes, so we compile them ourselves.

This folder is everything the build needs besides the upstream sources. The app
is not touched: nothing here is used by `npm` or by Tauri.

What comes out, per platform, is **the official zip with only its `x2t` replaced
by ours**: `x2t-binaries-<linux|macos|windows>-<x64|arm64>-10.0.0.169-own4.zip`,
and its `.sha256`. `-own4` is the build with patches 0001 to 0023: those of
`-own3` (0001 to 0017), keep with next and keep lines together in ODT (0018),
and five fixes of `Euro-Office/core` (0019 to 0023): saving a presentation
whose notes have no notes master, ODF styles whose parents form a cycle, RTF
form fields, currency formats with a literal `[`, and tracked changes in legacy
VML text boxes of DOCX. The `-own`, `-own2` and
`-own3` zips, with 13, 14 and 17 patches, keep their name and their sha256. The
patches touch `OdfFile/`, `OOXML/Binary/Presentation/`, `OOXML/PPTXFormat/`
and `RtfFile/Format/` only, which are linked statically into the `x2t` executable, so the 17
libraries of the official zip stay as they are.

Linux comes first in this file. macOS and Windows have their own sections,
"macOS" and "Windows", with their own steps; the patches, the tests and the
round trip are the same for all.

## How to rebuild (GitHub Actions)

Follow the steps in order. Nothing here publishes anything.

1. **Start the run.** The workflow is `.github/workflows/build-x2t-linux.yml`.
   It runs in the public repository (`delmarguillen/euro-office-lite`), where
   Actions minutes are free. Either:
   - push the branch to `feat/132-x2t-own-linux` of the public repository, or
   - when the workflow is on the default branch: *Actions → Build x2t for Linux
     from source → Run workflow*.
2. **Wait** about 25 minutes (the first run took 22). The jobs are:
   | Job | Runner | What it does |
   |---|---|---|
   | `plan` | x64 | picks the platforms |
   | `build` (`linux_64`, `linux_arm64`) | x64 | builds x2t, first at the tag, then with the patches |
   | `verify` (`linux_64`, `linux_arm64`) | x64, arm64 | runs our x2t against the official one |
   | `compare` | x64 | the round trip of x64 and arm64 must be the same |
3. **Check** the summary page of the run. Every job must be green, and:
   - `build`: the line `Identity at the tag: IDENTICAL…`. It means that our
     toolchain gives the official `x2t` byte for byte when there are no patches.
   - `build`: the line `With all the patches: KNOWN…`. It means that the patched
     `x2t` is the one of `known-results.txt`. `NEW…` is right only after adding
     or changing a patch: see "Add or change a patch".
   - `verify`: `version line` is `Version: 10.0.0.169` in both columns; the
     sections `PAGE field test: own`, `Header drawing test: own`, `Body
     placeholder test: own`, `Page break test: own`, `Time format test: own`,
     `Keep with next test: own`, `Notes master test: own`, `Style parent cycle
     test: own`, `RTF form field test: own` and `Currency bracket test: own`
     end in `all passed`; then `Round trip: the same as
     tests/roundtrip/expected.md` and `Format swap: OK: the swap of two
     currency formats changes the round trip table`.
   - `compare`: `The ODF round trip gives the same on x64 and arm64`.
4. **Take the result.** Artifacts `x2t-own-linux-x64` and `x2t-own-linux-arm64`
   hold the zip and its `.sha256`. `sha256sum -c *.sha256` must say `OK`. The
   same sha256 is in the summary of `build` (`zip: … sha256 …`).

### When a job fails

| What you see | What it means | What to do |
|---|---|---|
| `fetch-sources` fails with `sha256 of … is …, expected …` | ONLYOFFICE changed a file of `ONLYOFFICE-data/build_tools_data` | Stop. Do not change the sha256 in `fetch-sources.sh` without asking: the toolchain is no longer the one of the official build |
| `fetch-sources` or `official` fails with `could not download` or a curl error | GitHub or the network | Run the failed jobs again |
| `fetch-sources` or `deps` fails with `ERROR: build_tools is at …, expected …` or `ERROR: ICU is at …` | The tag `v10.0.0.169` of build_tools or `release-74-2` of ICU names another commit now | Stop and report. Do not change `BUILD_TOOLS_COMMIT` (`fetch-sources.sh`, `build_x2t.py`) or `ICU_COMMIT` (`build_x2t.py`) without asking |
| `… has local changes:` or `… is not the one of ICU …` | A checkout or the ICU headers of an earlier run were edited (on a machine; a runner starts empty) | Remove the folder it names and run again |
| `deps` fails while cloning boost or ICU | GitHub or the network | Run the failed jobs again |
| `Fail when a comparison did not match`, identity `failure` | x2t built at the tag is not the official one: the toolchain or the sources changed | Stop and report. Read `identity.log` in the artifact `x2t-logs-build-<arch>`. Do not ship the zip |
| `Fail when a comparison did not match`, first patches or all patches `failure` | The patched x2t is not the one of `known-results.txt` | If a patch changed, replace its line (see below). If nothing changed, stop and report |
| `x2t-at-tag`, `x2t-checkpoint` or `x2t-patched` fails | A compile or link error; the end of the log is in the job output | With a new patch: the patch does not compile with GCC 5.4 (C++14). Otherwise stop and report |
| `apply-patches.sh` fails | A patch does not apply on the ones before it | Fix the patch (see below) |
| `verify` fails with `ERROR: … fails with our x2t` | A test of a patch fails | Read `report.md` in `x2t-logs-verify-<arch>`. Do not ship the zip |
| `verify` fails with `ERROR: the round trip is not tests/roundtrip/expected.md` | Our x2t or the official one converts one of the 23 files differently | Read `roundtrip.diff` in `x2t-logs-verify-<arch>`. With a new patch that is expected: see "Add or change a patch". Otherwise stop and report |
| `verify` fails with `ERROR: the format swap check fails` | Two cells that swap their currency formats no longer change the round trip table: the comparison of `check_fixes.py` misses a wrong format | Read `format-swap.md` in `x2t-logs-verify-<arch>`. Stop and report |
| `compare` fails | x64 and arm64 convert differently | Read the diff in the job summary. Do not ship the zip |

A run that failed for the network can be run again as it is. Any other failure
needs a change in this folder first.

## How to rebuild (on a machine)

An x64 Linux host with `build-essential git curl perl p7zip-full zip unzip
python3 binutils binutils-aarch64-linux-gnu`. Ubuntu 24.04 is what the official
build uses. arm64 is cross-compiled
on the same host. About 4 GB of disk and 8 GB of memory.

```
PLATFORM=linux_arm64                       # or linux_64
ZIP=x2t-binaries-linux-arm64-10.0.0.169.zip   # the official zip of that platform
mkdir official && unzip -q $ZIP -d official

X2T_PATCHES=0 x2t-build/fetch-sources.sh WORK $PLATFORM
x2t-build/use-official-libs.sh WORK official $PLATFORM
export X2T_PLATFORM=$PLATFORM
python3 x2t-build/build_x2t.py WORK deps    # boost and the ICU headers
python3 x2t-build/build_x2t.py WORK x2t     # x2t at the tag
x2t-build/identity.sh WORK official $PLATFORM   # must end in IDENTICAL
x2t-build/apply-patches.sh WORK
python3 x2t-build/build_x2t.py WORK x2t     # x2t with the patches
x2t-build/check-known.sh WORK $PLATFORM         # must end in KNOWN
x2t-build/package-x2t.sh $ZIP WORK/core/build/bin/$PLATFORM/x2t out/${ZIP%.zip}-own4.zip

mkdir own && unzip -q out/${ZIP%.zip}-own4.zip -d own
x2t-build/verify.sh own official REPORT_DIR     # on a host of the platform
```

`verify.sh` runs x2t, so it needs a host of the platform. On x64 an arm64 x2t
runs with `qemu-user-static`:
`X2T_EMULATOR="qemu-aarch64-static -L WORK/build_tools/tools/linux/sysroot/ubuntu16-arm64-sysroot"`.

A host that cannot reach `github.com/…/raw` (403) can take the files of
`build_tools_data` from the other GitHub hosts; the sha256 are checked all the
same:
`X2T_DATA_URL=https://raw.githubusercontent.com/ONLYOFFICE-data/build_tools_data/master`
`X2T_LFS_URL=https://media.githubusercontent.com/media/ONLYOFFICE-data/build_tools_data/master`.

## Add or change a patch

1. Put the patch in `patches/` with the next number (`git format-patch`
   format, with an `Origin:` trailer). It must apply with `git am` after the
   ones before it.
2. Rebuild, Linux, macOS and Windows. `build` ends with `With all the patches:
   NEW…`, and its step "Compare with the known result" prints a line
   `PLATFORM  TREE  SHA256` for each platform.
3. Add the five lines to `known-results.txt`, each with the comment of the line
   it replaces and the new run. The next run says `KNOWN`.
4. If the patch changes what the round trip gives, `verify` fails with
   `the round trip is not tests/roundtrip/expected.md`. Read `roundtrip.diff`:
   when every changed line is what the patch is for, copy the `roundtrip.md` of
   `x2t-logs-verify-x64` (Linux) over `tests/roundtrip/expected.md`.

`CHECKPOINT_PATCHES` in the workflow builds `linux_64` once more with only the
first patches, for which `known-results.txt` has a result of the full route. It
can be left empty.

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
| 0013 | Euro-Office/core `5932875ce` | DOCX → ODT: a header drawing keeps its anchor when the section starts with a table |
| 0014 | own | DOCX → ODT: a continuous section keeps the page (0003) only when nothing of the page changes and its first paragraph has no page break before it |
| 0015 | own | PPTX → ODP: a body placeholder without type and index (`<p:ph/>`, as LibreOffice exports it) takes the position and size of the body of its layout |
| 0016 | own | DOCX → ODT: a manual page break is `fo:break-before` of the next paragraph, not `text:soft-page-break`, also after text in its run; ODT → DOCX: a page break before a paragraph starts a section only when the page style changes |
| 0017 | own | XLSX ↔ ODS: `hh:mm` and `mm:ss` are time styles; `[h]:mm:ss` is a time style with `number:truncate-on-overflow="false"`, its cells durations, and comes back as `[h]` |
| 0018 | own | DOCX → ODT: `w:keepNext` and `w:keepLines` become `fo:keep-with-next` and `fo:keep-together` for every paragraph and paragraph style; in a table only an off of `w:keepNext` is written, as upstream writes no on there |
| 0019 | Euro-Office/core#472 `fa6aa3653` | PPTX/ODP: saving an Editor.bin with notes slides but no notes master no longer crashes; that notes master gets a default theme |
| 0020 | Euro-Office/core#463 `13688abf5` | ODS → XLSX, ODT → DOCX: a style whose parents lead back to itself drops the link that closes the cycle, instead of a conversion that never ends |
| 0021 | Euro-Office/core#471 `b628b67f8` | RTF: `\formfield` and `\ffdeftext` no longer make the import abort; `\fftypetxt` keeps the type of a text form field |
| 0022 | Euro-Office/core#462 `4f92eea38` | XLSX → ODS: a currency format with a literal `[` after its token keeps its number part and the place of its symbol |
| 0023 | Euro-Office/core#312 `b57a227a9` | DOCX: the tracked insertions and deletions of a legacy VML text box (`w:pict`, no `mc:AlternateContent`) are kept when the document is opened |

The Euro-Office commits are taken without their tests and build files
(`OdfFile/Test/`, `OOXML/test/`, `CMakeLists.txt`, `REUSE.toml`, `TESTING.md`),
which only exist there. Three of them needed a hand, and two applied with less
context: `Backport-Note:` in the patch says what was done.

Tests, all `SCRIPT X2T_DIR`, all run by `verify.sh`:
- `tests/test_page_field.py` (patch 0012): 8 of 18 cases fail with the official
  x2t, none with ours.
- `tests/test_header_drawing.py` (patch 0013), with the fixture of the fix:
  1 of 3 checks fails with the official x2t, none with ours.
- `tests/test_body_placeholder.py` (patch 0015): a slide whose body is `<p:ph/>`
  and the same slide with `<p:ph idx="1"/>`, to ODP and back. 4 of 5 checks fail
  with the official x2t, none with ours.
- `tests/test_page_break.py` (patch 0016): a page break after a paragraph,
  three ways, to ODT twice and back to DOCX. 8 of 9 checks fail with the
  official x2t, none with ours.
- `tests/test_time_formats.py` (patch 0017): seven time formats to ODS twice
  and back to XLSX. 3 of 7 cells fail with the official x2t, none with ours.
- `tests/test_keep_with_next.py` (patch 0018): keep with next and keep lines
  together, direct and by style, to ODT twice and back to DOCX, and keep with
  next turned off on a paragraph in a table under a style that turns it on.
  All 9 checks fail with `-own3`; the 3 of the table fail with `-own4`.
- `tests/test_notes_master.py` (patch 0019): two ODP of Euro-Office/core#472
  and a python-pptx deck, with notes, saved as PPTX and ODP. 4 of 6 saves end
  in SIGSEGV with `-own3`.
- `tests/test_style_parent_cycle.py` (patch 0020): the ODS and ODT of
  Euro-Office/core#463, with a time limit. With `-own3` the ODS never opens
  and the DOCX has a `w:basedOn` cycle.
- `tests/test_rtf_formfield.py` (patch 0021): the four RTF of the tests of
  Euro-Office/core#471. With `-own3` the number type of a text form field is
  lost; the other three pass, as the missing return happens to work there.
- `tests/test_currency_bracket.py` (patch 0022): the XLSX of
  Euro-Office/core#462 to ODS. With `-own3` x2t aborts.
- `tests/test_vml_textbox_revisions.py` (patch 0023): a body paragraph and two
  legacy VML text boxes with no revision, an insertion, and an insertion and a
  deletion, opened through Editor.bin and saved as DOCX. With `-own3` and
  without 0023 the boxes lose the inserted and the deleted text with their
  revisions: 2 of 6 checks fail.
- `tests/test_vml_textbox_nested.py` (patch 0023): a legacy VML text box with
  paragraphs, a table, a PAGE field, a content control and a picture, with and
  without revisions, to DOCX through Editor.bin. Without revisions it has to
  pass with `-own3` too: 0023 reads every VML text box with another reader, and
  this shows that it keeps what the old one kept.

The fixtures of the tests of patches 0012, 0015 and 0016 come from
`tools/odf-fidelity/gen_odf_gaps.py`; those of patches 0019 to 0022 from the
pull requests their tests name.

The round trip, also run by `verify.sh`: the 23 files of `tests/roundtrip/src`
go through `tools/odf-fidelity/roundtrip.py` with the official x2t and with
ours, and `check_fixes.py` writes what each kept (`roundtrip.md`). The result
must be `tests/roundtrip/expected.md` on every platform. Four of them are
the cases of patch 0014 (`continuous-*.docx`, from
`tools/odf-fidelity/gen_sections.py`): a continuous section with the same page,
with other paper, with other top and bottom margins, and with a page break
before its first paragraph. For them `check_fixes.py` also lists where the ODT
starts a page (`ODT: pages`). Number formats are compared by sheet, cell and
format, and `tests/test_format_swap.py` checks that: it swaps the formats of
the euro cell and the dollar cell of our round trip of `numfmt.xlsx` and must
see the table change. The files are kept
in the repository so that Linux and macOS convert the same bytes;
`tests/roundtrip/make-fixtures.sh` wrote them, on Linux, with the generators of
`tools/odf-fidelity` and LibreOffice.

## The two routes

**The short route** is what the workflow runs. It builds what ends up inside the
`x2t` executable and nothing else:

- `fetch-sources.sh` gets `core` and `build_tools` at the tag, checks that they
  are the commits of the tag (`CORE_COMMIT`, `BUILD_TOOLS_COMMIT`; build_tools
  also in a checkout of an earlier run, and without local changes), and the toolchain
  of the official Linux builds: the Ubuntu 16.04 sysroots (gcc 5.4, glibc 2.23)
  and qmake of Qt 5.9.9, from the packages ONLYOFFICE publishes for
  `build_tools`, pinned by sha256. For arm64 the compiler is the
  `aarch64-linux-gnu-g++` of the amd64 sysroot, the libraries are the ones of
  the arm64 sysroot and qmake is the one of the host, as in `build_tools`.
- `use-official-libs.sh` puts the 17 libraries and ICU of the official zip
  where the makefile of x2t looks for them. The two ICU libraries are copied
  the way they were before ONLYOFFICE packaged them: without the
  `.gnu_debuglink` section, and `libicuuc` with a `.comment` section. Only the
  link sees these copies; the zip keeps the official files. See "Why ICU is
  copied as built".
- `build_x2t.py WORK deps` builds boost (headers and four static libraries) and
  copies the ICU headers of `release-74-2`, checked by commit (`ICU_COMMIT`);
  headers of an earlier run must be the ones of that checkout. That is all the
  third-party code x2t compiles with. `build_x2t.py` checks the commit of
  `build_tools` again before it runs its scripts.
- `build_x2t.py WORK x2t` runs qmake and make, through `build_tools`, for the
  13 static libraries and x2t.

No V8, no ICU build, no OpenSSL: they are only inside the libraries, which come
from the official zip.

**The full route** (`full_route` in the workflow, x64 only) also builds the 17
libraries, with V8 from source: `build_x2t.py WORK thirdparty v8 core`, then
`package.sh`. It is how the first run showed that our build is the official
one, library by library. It is not needed for a release.

For x64 there is a replacement when a package of ONLYOFFICE cannot be
downloaded: `fetch-sources.sh` builds the sysroot from the Ubuntu archive with
ONLYOFFICE's own recipe (`make-sysroot.sh`, needs `debootstrap` and root) or
uses the qmake of the host (`qt5-qmake`, `qtbase5-dev-tools`), and says so in
its log. arm64 needs the official packages.

`ci/` holds the helpers of the workflow: each stage keeps its log and its time,
and a monitor samples memory and disk.

## macOS

The same short route, on a Mac of each architecture. What differs from Linux:

| | Linux | macOS |
|---|---|---|
| Where it builds | x64 host, arm64 cross-compiled | `macos-15` for `mac_arm64`, `macos-15-intel` for `mac_64`: `build_tools` builds for the host, and the checks run the x2t they just built |
| Compiler | gcc 5.4 of the Ubuntu 16.04 sysroot | the Xcode of the runner whose macOS SDK is the one of the official x2t (26.5), or the nearest one; `macos/select-xcode.sh` says which and why |
| qmake | Qt 5.9.9 of `build_tools_data` | Qt 5.15.19, the two files `bin/qmake` and `mkspecs/` of the Homebrew bottle of `qt@5`, by sha256 (`macos/fetch-qmake.sh`). `build_tools_data` has no Qt for macOS |
| Libraries of the official zip | 17 `lib*.so` and two of ICU | 17 frameworks (`macos/use-official-frameworks.sh`). ICU is inside `UnicodeConverter.framework`; three empty static libraries stand for the ones `icu.pri` names |
| After the link | nothing | `install_name_tool -add_rpath @executable_path`, as `build_tools` does, and an ad hoc signature: `codesign --force --sign -`, no certificate, no hardened runtime |
| x2t at the tag | the official one byte for byte (`identity.sh`) | cannot be: the official x2t carries ONLYOFFICE's signature. `macos/compare_official.py` compares the load commands, each section and the imported symbols |
| Same result twice | `known-results.txt` | `known-results.txt`, and each push builds every platform on two runners and compares the zips |

### How to rebuild (GitHub Actions)

1. **Start the run.** The workflow is `.github/workflows/build-x2t-macos.yml`.
   Either:
   - push the branch to `feat/132-x2t-own-linux` of the public repository (the
     Linux workflow starts too), or
   - when the workflow is on the default branch: *Actions → Build x2t for macOS
     from source → Run workflow*. Tick `twice` to build on two runners.
2. **Wait** about 45 minutes; the Intel runner sets the pace. The jobs are:
   | Job | Runner | What it does |
   |---|---|---|
   | `plan` | Linux | picks the platforms and the copies |
   | `build` (`mac_arm64`, `mac_64`; copies `a` and `b` on a push) | `macos-15`, `macos-15-intel` | builds x2t, first at the tag, then with the patches; packages and checks the zip |
   | `verify` (`mac_arm64`, `mac_64`) | `macos-15`, `macos-15-intel` | runs our x2t against the official one |
   | `compare` | Linux | copies `a` and `b` must be the same zip |
3. **Check** the summary page of the run. Every job must be green, and:
   - `build`: the line `Zip: OK: the zip is the official one with our x2t,
     signed and ready to run`. It stands for: everything but x2t is the official
     zip, same minimum macOS as the official x2t, frameworks looked for in the
     folder of x2t, `codesign --verify --strict` on x2t and on the 17 frameworks,
     and x2t prints its version from the unpacked zip.
   - `build`: the line `With all the patches: KNOWN…`. `NEW…` is right only
     after adding or changing a patch, or the first time on a new Xcode.
   - `build`: the line `x2t at the tag against the official one: DIFFERENT: 14
     of 17…` is a report, and 14 is what it says today: see "macOS, run
     47189573197" for why. More than 14, or a line under `library only in`
     that is not about a version, is new: stop and report.
   - `verify`: `version line` is `Version: 10.0.0.169` in both columns; in
     `Libraries loaded at start` the row `own` says `17`, and `none` under
     `anything else`; the five tests end in `all passed`; then `Round trip: the
     same as tests/roundtrip/expected.md` and `Format swap: OK…`.
   - `compare`: `two runners gave the same zip` for each architecture.
4. **Take the result.** Artifacts `x2t-own-macos-arm64` and `x2t-own-macos-x64`
   hold the zip and its `.sha256`. `shasum -a 256 -c *.sha256` must say `OK`.
   Unpack the zip with `unzip` or `ditto -x -k`: the frameworks need their
   symbolic links.

### When a macOS job fails

| What you see | What it means | What to do |
|---|---|---|
| `fetch-sources` fails with `sha256 of the qt@5 bottle is …` | ghcr.io served another file | Run the failed jobs again. If it repeats, stop and report: do not change the sha256 without asking |
| `fetch-sources` fails with `qmake looks for its mkspecs in …` | The qmake of the bottle does not find its own files | Stop and report |
| `official`, `fetch-sources` or `deps` fails with a download, curl or clone error | GitHub or the network | Run the failed jobs again |
| `Prepare the runner` warns `… is not ready to build` | The Xcode that was picked has a pending licence or first launch; the build goes on with the default Xcode | Nothing, but `known` may then say `DIFFERENT` |
| `x2t-at-tag` or `x2t-patched` fails | A compile or link error; the end of the log is in the job output | `Undefined symbols` naming `icu` or `u_…`: x2t now needs ICU code, the empty libraries no longer do; stop and report. With a new patch: the patch does not compile with Clang. Otherwise stop and report |
| `Fail when a check did not pass`, known result `failure` | The patched x2t is not the one of `known-results.txt` | Look at the line `Xcode:` in the summary. If it is not the Xcode named in the line of `known-results.txt`, the runner image changed: check that `compare` is green, then replace the line. If the Xcode is the same and no patch changed, stop and report |
| `Fail when a check did not pass`, zip `failure` | One of the checks of `macos/check-zip.sh` | Read `check-zip.log` in `x2t-logs-build-macos-<arch>`; each failed check is a line `ERROR:`. Do not ship the zip |
| `verify` fails with `ERROR: the check of this system fails with our x2t` | x2t loads a library from outside its folder, or not the 17 frameworks | Read `loaded-libraries-own.txt` in `x2t-logs-verify-macos-<arch>`. Do not ship the zip |
| `verify` fails with `ERROR: … fails with our x2t` or `the round trip is not …` | As on Linux | As on Linux |
| `compare` fails | Two runners built different x2t: the build is not reproducible | Stop and report. Do not add the sha256 to `known-results.txt` |

### How to rebuild (on a Mac)

A Mac of the architecture to build for, with Xcode, `git` and `python3`. No
Homebrew and no Qt: `fetch-sources.sh` downloads qmake.

```
PLATFORM=mac_arm64                         # or mac_64, on an Intel Mac
ZIP=x2t-binaries-macos-arm64-10.0.0.169.zip   # the official zip of that platform
mkdir official && unzip -q $ZIP -d official
export DEVELOPER_DIR="$(x2t-build/macos/select-xcode.sh)"

X2T_PATCHES=0 x2t-build/fetch-sources.sh WORK $PLATFORM
x2t-build/use-official-libs.sh WORK official $PLATFORM
export X2T_PLATFORM=$PLATFORM
python3 x2t-build/build_x2t.py WORK deps    # boost and the ICU headers
python3 x2t-build/build_x2t.py WORK x2t     # x2t at the tag
python3 x2t-build/macos/compare_official.py WORK/core/build/bin/$PLATFORM/x2t official/x2t
x2t-build/apply-patches.sh WORK
python3 x2t-build/build_x2t.py WORK x2t     # x2t with the patches
x2t-build/check-known.sh WORK $PLATFORM         # must end in KNOWN
x2t-build/package-x2t.sh $ZIP WORK/core/build/bin/$PLATFORM/x2t out/${ZIP%.zip}-own4.zip
x2t-build/macos/check-zip.sh out/${ZIP%.zip}-own4.zip $ZIP   # must end in OK

mkdir own && unzip -q out/${ZIP%.zip}-own4.zip -d own
x2t-build/verify.sh own official REPORT_DIR
```

`verify.sh` needs `python-docx openpyxl python-pptx lxml`; the workflow installs
them in a virtual environment.

## Windows

The same short route, on Windows x64 and arm64. The arm64 build is described in
"Windows arm64" below; this part is about x64. What differs from Linux and macOS:

| | Linux | Windows |
|---|---|---|
| Where it builds | x64 host, arm64 cross-compiled | `windows-2022`, under Git Bash, as every script here expects |
| Compiler | gcc 5.4 of the Ubuntu 16.04 sysroot | MSVC 14.29 (toolset v142, `cl` 19.29.30159), the one of the official `x2t.exe`. The runner has it inside Visual Studio 2022; `windows/msvc.py` finds it by its version and says which and why |
| System headers and libraries | the sysroot (glibc 2.23) | the Windows SDK whose import libraries are of build 27412, as the official `x2t.exe` records: 10.0.19041.0. Its C runtime headers hold code that ends up inside `x2t.exe` |
| qmake and jom | Qt 5.9.9 of `build_tools_data`, make | Qt 5.15.2 for MSVC 2019: `bin/qmake.exe` and `mkspecs/` of the `qtbase` package of download.qt.io; jom 1.1.7. Both by sha256 (`windows/fetch-tools.sh`) |
| Libraries of the official zip | 17 `lib*.so` and two of ICU | 17 DLLs and `icuuc74.dll`. The linker needs an import library for each: `windows/import_libs.py` writes them from the export tables of the DLLs (`lib /def`), and checks that every symbol the official `x2t.exe` imports is there |
| Work folder | any | `C:/workspace/oo_release_v10.0.0`, the one of the official build: `x2t.exe` holds the path of three source files |
| Year | not in x2t | the version resource has the year of the build; it is set to 2026, the one of the official `x2t.exe` (`X2T_YEAR`) |
| After the link | nothing | nothing. `x2t.exe` is not signed (the official one carries the Authenticode signature of ONLYOFFICE) |
| x2t at the tag | the official one byte for byte (`identity.sh`) | the official one apart from its signature, its checksum and two time stamps: `windows/compare_official.py` must end in `SAME` |
| Same result twice | `known-results.txt` | `known-results.txt`; `x2t.exe` is linked with `/Brepro`, and each push builds on two runners and compares the zips |
| The zip | `zip` | `windows/package_x2t.py` (Git Bash has no `zip`): every other entry is copied as it is in the official zip |

### How to rebuild (GitHub Actions)

1. **Start the run.** The workflow is `.github/workflows/build-x2t-windows.yml`.
   Either:
   - push the branch to `feat/145-x2t-win-arm64` of the public repository, or
   - when the workflow is on the default branch: *Actions → Build x2t for
     Windows from source → Run workflow*. Tick `twice` to build on two runners.
2. **Wait** about 30 minutes: the stages of `build` add up to 24, and `verify`
   starts when `build` ends. The jobs are:
   | Job | Runner | What it does |
   |---|---|---|
   | `plan` | Linux | picks the copies |
   | `survey` | `windows-2022`, `windows-2025` | reports what each image has: Visual Studio, MSVC toolsets, Windows SDKs, CPU, memory, disk, Python |
   | `build` (copies `a` and `b` on a push) | `windows-2022` | builds `x2t.exe`, first at the tag, then with the patches; packages and checks the zip |
   | `verify` | `windows-2022`, `windows-2025` | runs our `x2t.exe` against the official one |
   | `compare` | Linux | copies `a` and `b` must be the same zip |
3. **Check** the summary page of the run. Every job must be green, and:
   - `build`: the lines `MSVC: 14.29.30133, the toolset 14.29 of the official
     x2t.exe` and `Windows SDK: 10.0.19041.0, its import libraries are of the
     build of the official x2t.exe`. Anything else comes with a warning: the
     image changed, see the table below.
   - `build`: the line `Import libraries: OK…`.
   - `build`: the line `x2t.exe at the tag against the official one: SAME:
     apart from the signature, the checksum and the time stamps, the two files
     are the same bytes`. It stands for: the compiler, the Windows SDK, qmake,
     the sources and the import libraries are the ones of the official build.
   - `build`: the line `Code with /Brepro against without: .text: 413 bytes
     differ, in 368 places; … +32 in 364 places, +40 in 4 places`: see "Windows,
     run 47357819471" for what it means.
   - `build`: the line `With all the patches: KNOWN…`. `NEW…` is right only
     after adding or changing a patch.
   - `build`: the line `Zip: OK: the zip is the official one with our x2t.exe,
     which starts from it`.
   - `verify`, on both images: `version line` is `Version: 10.0.0.169` in both
     columns; under `DLLs loaded when x2t.exe runs` the two lines `OK: our
     x2t.exe loads the 22 DLLs of its folder from it, the same as the official
     one, and nothing from outside Windows`; the five tests end in `all passed`;
     then `Round trip: the same as tests/roundtrip/expected.md` and `Format
     swap: OK…`.
   - `compare`: `two runners gave the same zip`.
4. **Take the result.** The artifact `x2t-own-windows-x64` holds
   `x2t-binaries-windows-x64-10.0.0.169-own4.zip` and its `.sha256`.
   `sha256sum -c *.sha256` must say `OK`.

### When a Windows job fails

| What you see | What it means | What to do |
|---|---|---|
| A warning `MSVC: …, the newest one: there is no toolset 14.29` | The image no longer has the toolset v142 | The build goes on with another compiler and `known` says `DIFFERENT`. Stop and report: do not ship that zip as the known one |
| A warning `Windows SDK: …, the newest one: no Windows SDK has import libraries of build 27412` | The image no longer has the Windows SDK 10.0.19041.0 (`windows-2025` does not have it) | As above. That SDK comes with the Visual Studio installer (component `Microsoft.VisualStudio.Component.Windows10SDK.19041`); this build has no way to fetch it by sha256 |
| `Prepare the runner` fails with `vcvarsall.bat did not give …` | Visual Studio refused the toolset or the SDK that was picked | Read `msvc.log` in `x2t-logs-build-windows-x64`. Stop and report |
| `fetch-sources` fails with `sha256 of … is …, expected …` | download.qt.io or the mirror of jom served another file | Run the failed jobs again. If it repeats, stop and report: do not change the sha256 without asking |
| `official`, `fetch-sources` or `deps` fails with a download, curl or clone error | GitHub or the network | Run the failed jobs again |
| `official-libs` ends in `ERROR: …` | A symbol the official `x2t.exe` imports is not in the import libraries, or `lib` failed | Stop and report. Do not edit the `.def` files by hand |
| `x2t-at-tag` or `x2t-patched` fails | A compile or link error; the end of the log is in the job output | `unresolved external symbol`: x2t now needs something the DLLs of the zip do not export; stop and report. With a new patch: the patch does not compile with MSVC. `the year of the build could not be set`: see `build_x2t.py`, `pin_year`; stop and report |
| `Fail when a check did not pass`, x2t at the tag `failure` | `x2t.exe` built without patches is not the official one: the toolset, the Windows SDK, qmake or the sources changed | Read `compare-official.log` in `x2t-logs-build-windows-x64`: the rows marked `≠` and the table of sections say what differs. Stop and report. Do not ship the zip |
| `Fail when a check did not pass`, known result `failure` | The patched `x2t.exe` is not the one of `known-results.txt` | Look at the lines `MSVC:` and `Windows SDK:` of the summary. If they are not the ones named in the line of `known-results.txt`, the image changed: stop and report. If they are the same and no patch changed, stop and report too |
| `Fail when a check did not pass`, zip `failure` | One of the checks of `windows/check-zip.sh` | Read `check-zip.log` in `x2t-logs-build-windows-x64`; each failed check is a line `ERROR:`. Do not ship the zip |
| `verify` fails with `ERROR: the check of this system fails with our x2t` | `x2t.exe` does not start, or loads a DLL from outside its folder and Windows, or not the 22 of its folder | Read `report.md` and `loaded-*-own.txt` in `x2t-logs-verify-<image>`. Do not ship the zip |
| `verify` fails with `ERROR: … fails with our x2t` or `the round trip is not …` | As on Linux | As on Linux |
| `compare` fails | Two runners built different `x2t.exe`: the build is not reproducible | Stop and report. Do not add the sha256 to `known-results.txt` |

### How to rebuild (on a Windows machine)

Windows x64 with Visual Studio 2019 or 2022 (C++ tools with the toolset
"MSVC v142 - VS 2019 C++ x64/x86 build tools" 14.29 and the Windows 10 SDK
10.0.19041.0), Git for Windows and Python 3. Everything runs in Git Bash. No
Qt: `fetch-sources.sh` downloads qmake and jom.

```
git config --global core.autocrlf false    # before cloning this repository
PLATFORM=win_64
ZIP=x2t-binaries-windows-x64-10.0.0.169.zip   # the official zip
WORK=C:/workspace/oo_release_v10.0.0           # this folder, or x2t.exe differs
mkdir -p $WORK official && unzip -q $ZIP -d official

X2T_PATCHES=0 x2t-build/fetch-sources.sh $WORK $PLATFORM
x2t-build/use-official-libs.sh $WORK official $PLATFORM   # must end in OK
export X2T_PLATFORM=$PLATFORM
python x2t-build/build_x2t.py $WORK deps                  # boost and the ICU headers
X2T_BREPRO=0 python x2t-build/build_x2t.py $WORK x2t      # x2t.exe at the tag
python x2t-build/windows/compare_official.py $WORK/core/build/bin/$PLATFORM/x2t.exe official/x2t.exe
x2t-build/apply-patches.sh $WORK
python x2t-build/build_x2t.py $WORK x2t                   # x2t.exe with the patches
x2t-build/check-known.sh $WORK $PLATFORM                  # must end in KNOWN
x2t-build/package-x2t.sh $ZIP $WORK/core/build/bin/$PLATFORM/x2t.exe out/${ZIP%.zip}-own4.zip
x2t-build/windows/check-zip.sh out/${ZIP%.zip}-own4.zip $ZIP   # must end in OK

mkdir own && unzip -q out/${ZIP%.zip}-own4.zip -d own
x2t-build/verify.sh own official REPORT_DIR
```

`python x2t-build/windows/msvc.py $WORK` says which toolset and which Windows
SDK the build will take. `verify.sh` needs `python-docx openpyxl python-pptx
Pillow lxml`; the workflow installs them in a virtual environment.

### Windows arm64

The same build, cross-compiled for arm64 on `windows-2022` with the same
toolset v142 and the same Windows SDK 10.0.19041.0, as `build_tools` does for
the official arm64 `x2t.exe`; it is checked on `windows-11-arm`, where it runs
natively. What differs from x64:

| | x64 | arm64 |
|---|---|---|
| The official zip | `x2t-binaries-windows-x64-10.0.0.169.zip` of the dependencies release, by sha256 | made by the build from `DesktopEditors_arm64.zip` v10.0.0 of ONLYOFFICE, by sha256 (`ci/platform.sh`): `windows/official_zip.py` takes the 22 files of `converter/` and adds `msvcp140.dll` and `vcruntime140.dll` for arm64 from the Visual Studio of the runner, which the Desktop zip does not have. Visual Studio ships them as ARM64X (arm64 code plus ARM64EC code); x2t.exe, a plain arm64 program, uses their arm64 code. Every other file must be plain arm64. It is uploaded as `x2t-official-windows-arm64` |
| Compiler | `cl` for x64 | `cl` for arm64 of the same toolset (`bin/Hostx64/arm64`, Visual Studio component `Microsoft.VisualStudio.Component.VC.14.29.16.11.ARM64`, which `ci/prepare-windows.sh` adds when the image lacks it) |
| Environment | `vcvarsall.bat x64` | the build runs in the x64 one, for qmake, jom and boost's `b2`; the compile and the link switch to `vcvarsall.bat x64_arm64` (`windows/msvc.py`, `to-arm64.bat`) |
| qmake | Qt 5.15.2, `win32-msvc` | Qt 6.5.3, the one of the official arm64 build: its `Qt6Core.dll` is the one of the Desktop Editors for arm64. `windows/fetch-tools.sh` sets up the qtbase packages for MSVC 2019 x64 (`qmake6.exe`, which runs on the host) and ARM64 (`bin/qmake.bat`, `bin/target_qt.conf` and the mkspecs, spec `win32-arm64-msvc`) as the Qt installer does. Qt 6 compiles with `/std:c++17` and `-permissive-`, and writes three more strings in the version resource: with Qt 5.15.2 the arm64 `x2t.exe` was 614 KB of code away from the official one |
| Import libraries | `lib /def /machine:x64` | `lib /def /machine:arm64`, from the arm64 DLLs |
| Starting `x2t.exe` | in `build` | not in `build` (an x64 runner cannot); in `verify`, on `windows-11-arm` |

#### How to rebuild (GitHub Actions)

1. **Start the run** as for x64: the workflow builds `win_64` and `win_arm64`
   in the same run.
2. **Check**, besides the x64 lines, in the jobs of `win_arm64`:
   - `build`: `MSVC: 14.29.…` and `Windows SDK: 10.0.19041.0…` as for x64, and
     `cl:` and `link:` of `Hostx64\arm64`.
   - `build`: `Official zip: OK: …x2t-binaries-windows-arm64-10.0.0.169.zip, 24
     files (2 of the runtime: msvcp140.dll vcruntime140.dll)…`.
   - `build`: `Import libraries: OK: 17 import libraries for arm64…`.
   - `build`: `x2t.exe at the tag against the official one: SAME…`.
   - `build`: `With all the patches: KNOWN…` (`NEW…` only after adding or
     changing a patch).
   - `build`: `Zip: OK: the zip is the official one with our x2t.exe (not
     started here)`.
   - `verify` on `windows-11-arm`: the same lines as for x64, but with 21 DLLs
     of the folder, not 22 (there is no `vcruntime140_1.dll` on arm64).
   - `compare`: `two runners gave the same zip` for arm64 too.
3. **Take the result**: the artifact `x2t-own-windows-arm64` holds
   `x2t-binaries-windows-arm64-10.0.0.169-own2.zip` and its `.sha256`;
   `x2t-official-windows-arm64` holds the official zip without our `x2t.exe`.

#### When an arm64 job fails

| What you see | What it means | What to do |
|---|---|---|
| A warning `no Visual Studio of the runner has the arm64 compiler of MSVC 14.29`, then `… could not be added` | The image lacks the arm64 tools of v142 and the Visual Studio installer could not add them | Read `runner.log` in `x2t-logs-build-windows-arm64`. Run the failed jobs again once; if it repeats, stop and report |
| `official` fails with `sha256 of DesktopEditors_arm64.zip` | GitHub served another file | Stop and report: do not change the sha256 without asking |
| `official` fails with `ERROR: … is for …, not for arm64` or `ERROR: …: neither in the zip nor in …` | The Desktop zip changed, or the runtime of the runner is not for arm64 | Stop and report |
| `Fail when a check did not pass`, x2t at the tag `failure`, on arm64 | The arm64 `x2t.exe` at the tag is not the official one. Check the line `qmake:` of the summary: it must name Qt 6.5.3 and `win32-arm64-msvc` | Read `compare-official.log` in `x2t-logs-build-windows-arm64`. Stop and report. Do not ship the zip |
| `verify` on `windows-11-arm` fails | As for x64 | As for x64 |

## What the runs showed

### The full route, run 46926556717 (2026-12-02)

`ubuntu-24.04`, 4 vCPU, 16 GB, patches 0001 to 0012:

| Job | Time | Peak memory | Disk written |
|---|---|---|---|
| `thirdparty`, cold | 48 min of build steps (V8 40 min, the rest 7 min), 53 min in all | 5.3 GB | 24 GB, 19 GB of them V8 |
| `core` | 18 min of build steps (core 16 min), 20 min in all | 8.3 GB | 5 GB |

- Without the patches the build gives an `x2t` that is byte for byte the
  official one once the `.comment` section of GCC is removed, and so are 14 of
  the 17 libraries, `libdoctrenderer.so` with its V8 among them.
- Linking the patched `x2t` against the official libraries gives the same
  executable as linking it against ours (`b62ad64f…`). That is why the short
  route is enough.

### The short route, run 47122420569 (2026-12-03)

`ubuntu-24.04` (4 vCPU, 16 GB) for `build`, `verify` of x64 and `compare`;
`ubuntu-24.04-arm` (4 vCPU, 16 GB) for `verify` of arm64. 22 minutes in all,
six jobs, the two builds side by side:

| Job | Time of the stages | Peak memory | Disk written |
|---|---|---|---|
| `build`, `linux_64` | 19 min 19 s: boost and ICU headers 3 min 08 s, x2t at the tag 11 min 07 s, with 12 patches 2 min 08 s, with 13 patches 1 min 44 s | 8.4 GB | 5.0 GB |
| `build`, `linux_arm64` | 13 min 37 s: boost and ICU headers 2 min 30 s, x2t at the tag 8 min 28 s, with 13 patches 1 min 45 s | 8.7 GB | 5.7 GB |
| `verify`, `linux_64` | 1 min 17 s | 1.1 GB | 1.3 GB |
| `verify`, `linux_arm64` | 1 min 06 s | 1.3 GB | 1.5 GB |

| | linux_64 | linux_arm64 |
|---|---|---|
| x2t at the tag, without `.comment` | the official one, `f581243d…` | the official one, `46434668…` |
| x2t with patches 0001 to 0012 | `b62ad64f…`, the one of the full route | not built |
| x2t with the 13 patches | `cad7d70e…`, 46 685 464 bytes | `42f19e06…`, 45 418 344 bytes |
| zip, sha256 | `d1f545c0…a251`, 62 844 760 bytes | `c8f315e1…0880`, 59 516 330 bytes |
| `test_page_field.py` | 18 of 18 (official: 10 of 18) | 18 of 18 (official: 10 of 18) |
| `test_header_drawing.py` | 3 of 3 (official: 2 of 3) | 3 of 3 (official: 2 of 3) |
| round trip of the 19 files | better than the official one in the patched features, nothing worse | the same as x64, line by line |

- The same commit built on another machine (a 4 vCPU container, arm64 x2t run
  with `qemu-user-static`) gave the same `x2t` at every step and the same two
  zips.
- Third-party code the short route needs: boost (headers and four static
  libraries) and the headers of ICU. The folder is 2.7 GB, 2.0 GB of it the
  boost checkout. No job of its own and no cache.
- Disk after the build: 3.7 GB of `core` (0.3 GB of it `core/build`), 1.2 GB of
  toolchain for x64 and 2.0 GB for arm64.

### macOS, run 47189573197 (2026-12-03)

`macos-15` (Apple M1, 3 vCPU, 7 GB, macOS 15.8.2) for `mac_arm64` and
`macos-15-intel` (Core i7-8700B, 4 vCPU, 14 GB, macOS 15.7.9) for `mac_64`.
Both have Xcode 16.0 to 16.4 and 26.0.1 to 26.3; none has the macOS SDK 26.5 of
the official x2t, and the build took Xcode 26.2 (17C52, SDK 26.2, Apple clang
17.0.0 `clang-1700.6.3.2`). x2t records the linker 956.6: that is `ld-classic`,
which `base.pri` asks for; `ld -v` of that Xcode says 1230.1. Each platform was
built on two runners:

| Job | Time of the stages | Peak memory | Disk written |
|---|---|---|---|
| `build`, `mac_arm64` | 19 min 27 s and 17 min 53 s: boost and ICU headers 5 min 57 s, x2t at the tag 10 min 17 s, with the 13 patches 2 min 14 s | 4.5 GB | 4.8 GB |
| `build`, `mac_64` | 40 min 59 s and 23 min 46 s: boost and ICU headers 10 min 09 s, x2t at the tag 24 min 51 s, with the 13 patches 4 min 26 s | 7.9 GB | 6.9 GB |
| `verify`, `mac_arm64` | 45 s | 4.0 GB | 0.8 GB |
| `verify`, `mac_64` | 2 min 12 s | 4.1 GB | 0.8 GB |

Memory is what the whole machine used; it was 4.0 GB (arm64) and 4.7 GB (x64)
before the build started. The two Intel runners took 25 and 14 minutes for the
same compilation: that is the runner, not the build. `verify` of `mac_arm64`
got no runner at first (GitHub was short of them) and passed when run again.

Run 47215923380, the same day, built it all again with the two lines in
`known-results.txt`: `KNOWN` in the four builds, the same two zips, every job
green. Its build stages took 19 min 36 s and 21 min 20 s (`mac_arm64`), 21 min
08 s and 31 min 43 s (`mac_64`). So far `mac_64` has taken between 21 and 41
minutes for the same work.

| | mac_arm64 | mac_64 |
|---|---|---|
| x2t with the 13 patches | `dbd0a024…`, 44 428 496 bytes | `bbaa15fb…`, 47 159 888 bytes |
| zip, sha256 | `860a82d2…ba97`, 41 828 463 bytes | `f1205038…a975`, 45 352 723 bytes |
| the same from the second runner | yes | yes |
| minimum macOS (official) | 11.0 (11.0) | 10.11 (10.11) |
| signature | ad hoc, `flags=0x2(adhoc)`, identifier `x2t` | the same |
| `codesign --verify --strict` | x2t and the 17 frameworks | x2t and the 17 frameworks |
| libraries loaded at start | 17 frameworks of its folder, 592 of the system, nothing else; the same list as the official x2t | 17 frameworks of its folder, 592 of the system, nothing else; the same list as the official x2t |
| `test_page_field.py` | 18 of 18 (official: 10 of 18) | 18 of 18 (official: 10 of 18) |
| `test_header_drawing.py` | 3 of 3 (official: 2 of 3) | 3 of 3 (official: 2 of 3) |
| round trip of the 19 files | `expected.md`, the 340 lines of Linux | `expected.md`, the 340 lines of Linux |

x2t at the tag against the official x2t (`compare-official.log`):

| | mac_arm64 | mac_64 |
|---|---|---|
| size | 44 428 400 against 44 122 144 bytes (+0.69 %) | 47 147 344 against 46 717 136 (+0.92 %) |
| of that, the signature | 362 512 against 105 344 bytes | 609 184 against 605 040 |
| code, `__TEXT,__text` | +36 496 bytes (+0.12 %) | +397 376 bytes (+1.19 %) |
| load commands, search paths, the 20 libraries | the same | the same |
| versions recorded for the system libraries | libc++ 2000.67 against 2100.43, Security 61901.60.40 against 61901.120.67 | the same two |
| imported symbols | the 849 of the official x2t and 5 more | the 857 of the official x2t and 4 more |
| strings, `__TEXT,__cstring` | the 5 296 of the official x2t and `10.0.0.169` | the 5 113 of the official x2t and 186 more |

- Fact: the two builds are not the same bytes, in any section with code or
  data. Fact: the official x2t was linked against the SDK 26.5 and its libc++
  2100.43, ours against the SDK 26.2 and libc++ 2000.67; the runners have no
  Xcode with the SDK 26.5.
- Fact: the extra imported symbols are all members of `std::basic_string` in
  libc++ (`find`, `rfind`, `compare` and one constructor), which the official
  x2t does not import. Guess: its newer libc++ headers compile them in place.
- Fact: the 186 strings that only our x64 `__cstring` has are all in the
  official file too, in its `__TEXT,__const`, which is 2 672 bytes larger than
  ours. The same text, laid out by another compiler.
- Fact: the mkspecs of Qt 5.9.9 and 5.15.19 (`common/*.conf` and
  `macx-clang/qmake.conf`; the feature files were not compared) set the same
  compiler flags for a release build with Clang on macOS: `-pipe -O2 -fPIC`
  and `-fvisibility=hidden`. Guess: the compiler and the SDK explain all of the
  difference; without ONLYOFFICE's build log it cannot be told apart from a
  flag of theirs.
- Fact: the signature of the official arm64 x2t hashes pages of 16 KB (2 687
  hashes), `codesign --sign -` hashes pages of 4 KB (10 759). That is the
  257 KB.
- The link prints `ld: warning: -ld_classic is deprecated and will be removed
  in a future release`. `base.pri` of core asks for that linker; an Xcode
  without it will need a change there.
- Third-party code: boost and the ICU headers, 2.6 GB, 1.9 GB of it the boost
  checkout. qmake and its mkspecs are 8.8 MB. `core` is 3.4 GB after the build.

### Windows, run 47357819471 (2026-12-04)

`windows-2022` (image `win22` 20261129.381.1, Windows 10.0.20348): 4 vCPU,
16 GB, 80 GB free on `C:`. It has Visual Studio Enterprise 2022 17.14 with the
MSVC toolsets 14.29.30133 (v142) and 14.44.35207 (v143), and the Windows SDKs
10.0.17763.0, 10.0.19041.0, 10.0.22621.0 and 10.0.26100.0. `windows-2025`
(image `win25-vs2026`) has Visual Studio 2026 with the toolsets 14.29.30133,
14.44.35207 and 14.52.37025, but only the Windows SDK 10.0.26100.0: it can run
`x2t.exe`, not build the official one. The build took MSVC 14.29.30133 (`cl`
19.29.30159, `link` 14.29.30159.0) and the Windows SDK 10.0.19041.0. It was
built on two runners:

| Job | Time of the stages | Peak memory | Disk written |
|---|---|---|---|
| `build` | 23 min 33 s and 23 min 30 s: boost and ICU headers 7 min 49 s, x2t at the tag 11 min 20 s, with the 13 patches 2 min 46 s | 5.9 GB | 4.8 GB |
| `verify`, `windows-2022` | 2 min 35 s | 2.5 GB | 0.8 GB |
| `verify`, `windows-2025` | 2 min 52 s | 2.8 GB | 0.9 GB |

Memory is what the whole machine used; it was 2.4 GB before the build started
(2.3 and 2.7 GB in `verify`). After the build: 4.5 GB of `core` (0.4 GB of it
`core/build`), of which 2.8 GB is boost and the ICU headers; qmake and its
`mkspecs` are 5 MB.

Run 47368974714, the same day, built it all again with the line `win_64` in
`known-results.txt` and the comparison at the tag as a check: `SAME` and
`KNOWN` in the two builds, the same zip, every job green. Its build stages took
23 min 03 s and 24 min 02 s; `verify`, 2 min 33 s and 3 min 46 s.

| | win_64 |
|---|---|
| x2t.exe with the 13 patches | 39 933 952 bytes, sha256 `eaede99e…c3ae` |
| zip | 49 544 383 bytes, sha256 `e6a11dae…5140` |
| the same from two runners | yes, `x2t.exe` and zip |
| import libraries | 17, with the 571 symbols the official `x2t.exe` imports from those DLLs |
| `x2t.exe` asks for | 38 DLLs and 996 symbols, the ones of the official `x2t.exe`, in the same order (`dumpbin /dependents` names the same 38) |
| DLLs loaded at start | 22 of its folder (17 of ONLYOFFICE, `icuuc74`, `icudt74`, `msvcp140`, `vcruntime140`, `vcruntime140_1`), 32 of Windows on `windows-2022` and 34 on `windows-2025`, nothing else; the same list as the official `x2t.exe` |
| DLLs loaded in a conversion from DOCX to ODT | the same 22, and 40 of Windows (41 on `windows-2025`); the same list as the official `x2t.exe` |
| `test_page_field.py` | 18 of 18 (official: 10 of 18) |
| `test_header_drawing.py` | 3 of 3 (official: 2 of 3) |
| round trip of the 19 files | the same as on Linux, line by line (`expected.md`, 340 lines) |

x2t at the tag against the official `x2t.exe` (`compare-official.log`):

- Fact: the two files have the same bytes in their 6 sections. Of the first
  39 920 128 bytes, 17 differ, all in the headers: the time stamp of the link
  (twice: file header and debug directory), the checksum, and the entry that
  says where the signature is. The official file then has 8 688 bytes more: its
  Authenticode signature.
- Fact: that only holds with the Windows SDK 10.0.19041.0, in the folder
  `C:\workspace\oo_release_v10.0.0` and with the year 2026. Run 47245797046
  built with the SDK 10.0.26100.0 in `C:/x2t-work`: same linker, same 38 DLLs
  and 996 imports, but `.text` 113 456 bytes smaller and 249 functions fewer.
  The C runtime headers of the newer SDK compare wide strings with a function
  of 428 bytes that uses SSE2 and AVX2; the ones of 10.0.19041.0 have a loop,
  which the compiler copies into each caller. The Rich header tells the two
  SDKs apart: 16 import libraries of build 33145 against 27412.
- Fact: three source files of `OdfFile` write their own path into `x2t.exe`
  (`__FILE__`), so the work folder is part of the result.
- Fact: `base.pri` asks PowerShell for the year and writes it into the
  copyright line of the version resource. `build_x2t.py` answers 2026 instead
  (`pin_year`), so that the build of January gives the same file.

Reproducibility:

- Fact: without `/Brepro`, the two runners gave files that differ in 2 bytes:
  the low byte of the two time stamps of the link.
- Fact: with `/Brepro` the two runners gave the same `x2t.exe`, at the tag
  (sha256 `7c08c367…6d83`) and with the patches, and so the same zip.
- Fact: `/Brepro` does not change the code. Linking the same objects with and
  without it, `.text` differs in 413 bytes: 368 addresses of data inside
  instructions, 364 of them 32 higher and 4 of them 40 higher (the four `lea`
  of the start-up code that load the bounds of two tables). `.pdata` differs
  in the address of the unwind data of each of the 69 413 functions, 40
  higher; `.data` and `.rsrc` are the same bytes. What moves is in `.rdata`:
  `/Brepro` adds an entry of 28 bytes to the debug directory and a record of
  36 bytes, and turns the time stamps into a hash of the contents.
- The zip is written by `windows/package_x2t.py` with the zlib of Python
  (1.3.1 on the runner); the same `x2t.exe` gave the same zip under zlib 1.3.

`x2t.exe` is not signed. Fact: it starts and converts on `windows-2022` and
`windows-2025` as it is, started from a shell and by a script. Not measured: a
machine whose policy (AppLocker, App Control) only lets signed programs run
would refuse it, and an antivirus can treat an unsigned program with more
suspicion than the official one.

### Windows arm64, run 47920696376 (2026-12-07)

Built on `windows-2022` (the image of the x64 run above), which has the arm64
compilers of v142 (`bin/HostX64/arm64` of 14.29.30133) and the arm64 libraries
of the Windows SDK 10.0.19041.0: nothing had to be installed. Checked on
`windows-11-arm` (image `win11-vs2026-arm64` 20261127.230.1, Windows
10.0.26200): 4 arm64 vCPU, 16 GB, Visual Studio 2026 and a native arm64 Python
3.13; Git Bash there is an x64 program run by the emulator.

- The official arm64 zip: 22 files of `converter/` of `DesktopEditors_arm64.zip`
  (sha256 `02bb5cdf…0e1e`), all plain arm64, and `msvcp140.dll` and
  `vcruntime140.dll` 14.44.35211 (ARM64X, signed by Microsoft) of the Visual
  Studio of the runner: sha256 `b059878b…35b0`, the same on both runners.
- `x2t.exe` at the tag: `SAME` as the official one, with the qmake of Qt 6.5.3.
  With the qmake of Qt 5.15.2 (run 47911799746) it was `DIFFERENT`: the same
  Rich header, but 614 KB less code and 96 bytes less of version resource.
- With the 14 patches: `x2t.exe` sha256 `12ec4411…d17d`, the line `win_arm64` of
  `known-results.txt`; zip `x2t-binaries-windows-arm64-10.0.0.169-own2.zip`,
  sha256 `f413551f…2e16`, the same on both runners.
- `verify` on `windows-11-arm`: `Version: 10.0.0.169`; our `x2t.exe` and the
  official one load the 21 DLLs of their folder from it (no
  `vcruntime140_1.dll` on arm64) and nothing from outside Windows; PAGE field
  test 18 of 18 and header drawing 3 of 3 (the official one fails 8 and 1); the
  round trip is `expected.md`; format swap OK.

| Job | Time of the stages | Peak memory | Disk written |
|---|---|---|---|
| `build` arm64 | 22 min 01 s and 21 min 59 s: boost and ICU headers 7 min 16 s, x2t at the tag 10 min 11 s, with the 14 patches 2 min 42 s | 5.6 GB | 5.0 GB |
| `build` x64, the same run | 20 min 35 s and 22 min 21 s | 6.1 GB | 4.6 GB |
| `verify`, `windows-11-arm` | 5 min 36 s, of which 1 min 50 s to download and unpack | 3.6 GB | 0.7 GB |
| `verify`, `windows-2022` and `windows-2025` | 2 min 52 s and 3 min 11 s | 2.5 and 3.0 GB | 0.8 and 0.9 GB |

## Why ICU is copied as built

On arm64 the linker (binutils 2.26.1) adds a few pieces of code of its own,
"veneers", for erratum 843419 of the Cortex-A53. It lays them out in the order
of a hash of their names, and a name holds two counters of the linker: the
files and the sections it has read so far (`e843419@00ae_0002c867_2ca534`). So
the bytes of `x2t` depend on how many sections the libraries listed before
x2t's own objects have. Those are the two of ICU.

The ICU libraries of the official zip have a `.gnu_debuglink` section, which a
linker does not write, and no `.comment`: they were stripped after the build.
Linked against them as they are, x2t at the tag differs from the official one
in 31 bytes: two of four veneers of one object change places (12 bytes) and the
build id follows (19 bytes). With one section fewer before x2t's objects it is
the official `x2t` byte for byte. `use-official-libs.sh` gets there by undoing
the stripping: `.gnu_debuglink` out of both libraries, `.comment` back in
`libicuuc` (`libicudata` is data only and never had one).

That the libraries were exactly like this on ONLYOFFICE's build machine is a
guess. That it gives the official bytes is a fact, and `identity.sh` checks it
in every run. x64 has no such veneers and gives the same `x2t` either way.

## Licence

x2t is AGPL-3.0 (ONLYOFFICE, with changes by Euro-Office contributors). The
patches and these scripts are what is needed to rebuild the binary we would
ship, and are published with it.
