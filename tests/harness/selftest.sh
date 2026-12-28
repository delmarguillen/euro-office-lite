#!/bin/bash
# selftest.sh: checks, without the app, the parts of run.sh that ask the page
# for its state and read the structure of a PDF, the validators and the second
# readers of a saved package (xlsx-model, zip-xpath), fetch_release.py, the
# checks of upgrade.sh with the app replaced by stubs, and the fake desktop
# portal with what run.sh makes of its answers. Needs bash 4 and python3; a
# check that needs node, pdffonts, mutool, pdftotext or dbus-daemon is skipped
# without it.
# Exit status: 0 every check passed, 1 otherwise.

HARNESS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/eol-selftest.XXXXXX")
export FAKE_ANSWER=$T/answer.txt
export FAKE_PAGE=$T/page.js

PASSED=0
FAILED=0
SKIPPED=0

cleanup() { rm -rf "$T"; }
trap cleanup EXIT

check() {
  local name=$1
  shift
  if "$@"; then
    PASSED=$(( PASSED + 1 ))
    echo "ok   $name"
    return
  fi
  FAILED=$(( FAILED + 1 ))
  echo "FAIL $name"
}

# check_with TOOLS NAME COMMAND...: a check that needs every tool of TOOLS.
check_with() {
  local tools=$1 tool
  shift
  for tool in $tools; do
    command -v "$tool" >/dev/null && continue
    SKIPPED=$(( SKIPPED + 1 ))
    echo "skip $1 (no $tool)"
    return
  done
  check "$@"
}

# --- a stand-in for ci/eo-inspect.py ---------------------------------------------

# FAKE_MODE says what it does with an expression: answer the text of
# FAKE_ANSWER, name no page, or run it in node after the script FAKE_PAGE,
# which makes the document the expression sees.
make_fake_inspector() {
  cat > "$T/fake-inspect.py" <<'EOF'
import os
import subprocess

DEFAULT_PATH = '/socket'
MODE = os.environ.get('FAKE_MODE', 'answer')


class FakeSocket:
    def settimeout(self, seconds):
        pass


class Inspector:
    def __init__(self, host, port, path, timeout):
        self.sock = FakeSocket()

    def wait_target(self):
        if MODE == 'no-page':
            raise RuntimeError('no Target.targetCreated arrived')
        return 'page-1'

    def evaluate(self, target, expression):
        if MODE == 'node':
            return {'value': run_in_node(expression)}
        with open(os.environ['FAKE_ANSWER'], encoding='utf-8') as answer:
            return {'value': answer.read().rstrip('\n')}

    def close(self):
        pass


def run_in_node(expression):
    with open(os.environ['FAKE_PAGE'], encoding='utf-8') as page:
        script = page.read() + '\nprocess.stdout.write(String(' + expression + '));'
    return subprocess.run(['node', '-e', script], capture_output=True, text=True, check=True).stdout


def render(value):
    return value['value']
EOF
}

# in_run_sh COMMAND...: runs COMMAND with the functions of run.sh, a case made
# of the CASE_* variables of the caller, the stand-in for the inspector and no
# waiting between tries: a second in all for a probe or a `do`.
in_run_sh() {
  (
    . "$HARNESS/run.sh"
    HARNESS_INSPECT=${FAKE_INSPECT-$T/fake-inspect.py}
    sleep() { :; }
    DO_SECONDS=1
    DO_ERROR_SECONDS=1
    declare -A CASE=()
    CASE[probe]=${CASE_PROBE-word-text.js}
    CASE[probe_seconds]=1
    [ -n "${CASE_DO:-}" ] && CASE[do]=$CASE_DO
    [ -n "${CASE_MATCH_1:-}" ] && CASE[match_1]=$CASE_MATCH_1
    [ -n "${CASE_MATCH_2:-}" ] && CASE[match_2]=$CASE_MATCH_2
    [ -n "${CASE_INPUT:-}" ] && CASE[input]=$CASE_INPUT
    [ -n "${CASE_TYPE:-}" ] && CASE[type]=$CASE_TYPE
    "$@"
  )
}

# Prints "OBSERVED | DETAIL" after the probe of the case.
probe_outcome() {
  mkdir -p "$T/case"
  probe_page "$T/case"
  echo "$OBSERVED | $DETAIL"
}

do_outcome() {
  mkdir -p "$T/case"
  run_do "do" "$T/case"
  echo "$OBSERVED | $DETAIL"
}

# --- the scripts ---------------------------------------------------------------------

test_syntax() {
  bash -n "$HARNESS/run.sh" || return 1
  bash -n "$HARNESS/lib.sh" || return 1
  bash -n "$HARNESS/upgrade.sh" || return 1
  local script
  for script in evaluate.py portal/fake_portal.py portal/test_fake_portal.py; do
    python3 -c 'import ast, sys; ast.parse(open(sys.argv[1]).read())' "$HARNESS/$script" || return 1
  done
}

# fetch_release.py leaves a file under its name only when it has the digest.
test_fetch_release_digest() {
  mkdir -p "$T/fetch"
  python3 -I "$HARNESS/test_fetch_release.py" "$HARNESS/fetch_release.py" "$T/fetch" > "$T/fetch.txt" && return
  cat "$T/fetch.txt"
  return 1
}

# The real ci/eo-inspect.py keeps a frame that comes with the handshake.
test_inspector_reads_frames() {
  python3 -I "$HARNESS/test_eo_inspect.py" "$HARNESS/../../ci/eo-inspect.py" > "$T/inspector.txt" && return
  cat "$T/inspector.txt"
  return 1
}

# Every probe, inside the expression the harness evaluates, is JavaScript.
test_probes_parse() {
  local probe
  for probe in "$HARNESS"/probes/*.js; do
    in_run_sh probe_expression "$probe" A1 > "$T/expression.js" || return 1
    node --check "$T/expression.js" || return 1
  done
}

# Every case with a probe or the pdf-structure check is for Linux, Windows or
# both: macOS has no channel to the page. It names a probe that exists.
test_probe_cases_are_for_linux() {
  local file
  for file in "$HARNESS"/cases/*.toml; do
    grep -Eq '^(probe|do|do_after_restart) = |^check = "pdf-structure"' "$file" || continue
    grep -Eq '^platforms = "(linux|windows|linux windows)"$' "$file" || { echo "     $file: for macos, or for no system"; return 1; }
    probe_files_exist "$file" || return 1
  done
}

probe_files_exist() {
  local file=$1 name
  while read -r name; do
    [ -f "$HARNESS/probes/$name" ] && continue
    echo "     $file: no probes/$name"
    return 1
  done < <(sed -n -E 's/^(probe|do|do_after_restart) = "([^ "]+).*/\2/p' "$file")
}

# --- the outcomes of a probe ---------------------------------------------------------

test_state_as_expected() {
  printf 'pages=3\ntext=1 Preface heading ii\n' > "$FAKE_ANSWER"
  local outcome
  outcome=$(CASE_MATCH_1='^pages=3$' CASE_MATCH_2='heading ii$' in_run_sh probe_outcome)
  [ "$outcome" = "state-as-expected | state: 2 lines" ] || return 1
  cmp -s "$T/case/state.txt" "$FAKE_ANSWER"
}

test_state_mismatch() {
  printf 'pages=3\ntext=1 Preface heading 2\n' > "$FAKE_ANSWER"
  local outcome
  outcome=$(CASE_MATCH_1='^pages=3$' CASE_MATCH_2='heading ii$' in_run_sh probe_outcome)
  [ "$outcome" = "state-mismatch | state: 2 lines; not found: heading ii\$" ]
}

test_probe_error_fails() {
  echo 'PROBE-ERROR no wb in the page: this probe was written for another sdkjs' > "$FAKE_ANSWER"
  local outcome
  outcome=$(CASE_MATCH_1='^A1' in_run_sh probe_outcome)
  [ "$outcome" = "probe-failed | probe: PROBE-ERROR no wb in the page: this probe was written for another sdkjs" ]
}

test_no_page_fails() {
  local outcome
  outcome=$(FAKE_MODE=no-page CASE_MATCH_1='^A1' in_run_sh probe_outcome)
  [[ $outcome == "probe-failed | probe: the inspector on port "*" named no page" ]]
}

test_no_inspector() {
  local outcome
  outcome=$(FAKE_INSPECT=$T/none.py CASE_MATCH_1='^A1' in_run_sh probe_outcome)
  [ "$outcome" = "no-inspector | no $T/none.py" ]
}

test_probe_needs_a_match() {
  echo 'pages=3' > "$FAKE_ANSWER"
  local outcome
  outcome=$(in_run_sh probe_outcome)
  [ "$outcome" = "bad-case-file | a probe needs a match_N" ]
}

test_missing_probe_file() {
  local outcome
  outcome=$(CASE_PROBE=no-such-probe.js CASE_MATCH_1='^A1' in_run_sh probe_outcome)
  [ "$outcome" = "probe-failed | no probe probes/no-such-probe.js" ]
}

test_do_ok() {
  echo 'OK updated, fields=true' > "$FAKE_ANSWER"
  local outcome
  outcome=$(CASE_DO=word-update-fields.js in_run_sh do_outcome)
  [ "$outcome" = " | do: OK updated, fields=true" ]
}

test_do_error_fails() {
  echo 'PROBE-ERROR no asc_setBorderSide in the page: this probe was written for another sdkjs' > "$FAKE_ANSWER"
  local outcome
  outcome=$(CASE_DO=sheet-style-border.js in_run_sh do_outcome)
  [ "$outcome" = "do-failed | do: PROBE-ERROR no asc_setBorderSide in the page: this probe was written for another sdkjs" ]
}

test_do_without_page_is_a_probe_failure() {
  local outcome
  outcome=$(FAKE_MODE=no-page CASE_DO=word-update-fields.js in_run_sh do_outcome)
  [[ $outcome == "probe-failed | do: the inspector on port "*" named no page" ]]
}

# --- the dialog a case waits for ------------------------------------------------------

# Prints the dialog of the case named in CASE_DIALOG_MATCH among two windows.
case_dialog_outcome() {
  dialogs_of() { printf '%s\n' '7 Could not open file' '9 Save File'; }
  CASE[dialog_match]=$CASE_DIALOG_MATCH
  case_dialog 1 || echo none
}

# The match is an extended regex and case matters: Open is not the "open" of
# a failed open.
test_dialog_of_the_case() {
  [ "$(CASE_DIALOG_MATCH=Save in_run_sh case_dialog_outcome)" = "9 Save File" ] || return 1
  [ "$(CASE_DIALOG_MATCH= in_run_sh case_dialog_outcome)" = "7 Could not open file" ] || return 1
  [ "$(CASE_DIALOG_MATCH=Open in_run_sh case_dialog_outcome)" = none ] || return 1
  [ "$(CASE_DIALOG_MATCH='not open' in_run_sh case_dialog_outcome)" = "7 Could not open file" ]
}

# The assertion a web process aborted on is in the detail of the case.
abort_outcome() {
  DETAIL=""
  note_app_abort "$1"
  echo "[$DETAIL]"
}

test_app_abort_is_noted() {
  printf '%s\n' '[EO] Document ready' "unique_ptr.h:719: x: Assertion 'get() != pointer()' failed." > "$T/abort.log"
  [ "$(in_run_sh abort_outcome "$T/abort.log")" = "[app log: Assertion 'get() != pointer()' failed]" ] || return 1
  [ "$(in_run_sh abort_outcome "$HARNESS/README.md")" = "[]" ]
}

# --- the tip of the presentation editor ----------------------------------------------

# Prints what close_feature_tip logged, with OUT in the folder of the test.
tip_outcome() {
  OUT=$T
  log() { echo "$*"; }
  close_feature_tip 1
}

# A page whose editor frame shows a tip with the button LABEL.
write_tip_page() {
  cat > "$FAKE_PAGE" <<EOF
var button = { textContent: " $1 ", click: function () {} };
var frameDocument = { querySelector: function (selector) { return selector === ".synch-tip-root .btn-div" ? button : null; } };
var frame = { contentWindow: { document: frameDocument } };
var document = { querySelector: function () { return frame; } };
EOF
}

test_tip_closed_in_a_presentation() {
  write_tip_page "Got it"
  local outcome
  outcome=$(FAKE_MODE=node CASE_PROBE= CASE_INPUT=page.odp CASE_TYPE=x in_run_sh tip_outcome)
  [ "$outcome" = "closed the tip with Got it" ]
}

test_no_tip_or_another_button() {
  local outcome
  write_tip_page "Learn more"
  outcome=$(FAKE_MODE=node CASE_PROBE= CASE_INPUT=page.pptx CASE_TYPE=x in_run_sh tip_outcome)
  [ "$outcome" = "no Got it tip in the window" ] || return 1
  echo 'var document = { querySelector: function () { return null; } };' > "$FAKE_PAGE"
  outcome=$(FAKE_MODE=node CASE_PROBE= CASE_INPUT=page.pptx CASE_TYPE=x in_run_sh tip_outcome)
  [ "$outcome" = "no Got it tip in the window" ]
}

# A document that is not a presentation is not asked: nothing is logged.
test_no_tip_outside_a_presentation() {
  echo 'OK Got it pressed' > "$FAKE_ANSWER"
  local outcome
  outcome=$(CASE_PROBE= CASE_INPUT=paragraph.docx CASE_TYPE=x in_run_sh tip_outcome)
  [ -z "$outcome" ]
}

# wants_inspector_for CASE: whether the case of that name starts the app with
# the inspector.
wants_inspector_for() { ( . "$HARNESS/run.sh"; read_case "$HARNESS/cases/$1.toml" && wants_inspector ); }

test_presentation_edits_start_with_the_inspector() {
  wants_inspector_for odp-open || return 1
  wants_inspector_for pptx-edit-save || return 1
  wants_inspector_for pptx-move-save || return 1
  wants_inspector_for docx-toc-fields || return 1
  ! wants_inspector_for potx-open || return 1
  ! wants_inspector_for docx-edit-save
}

# --- the probes, in node, against a page made of a few objects ------------------------

# A page with no editor, and one whose editor is the document editor: it has
# no workbook.
test_probe_names_what_is_missing() {
  local outcome
  echo 'var document = { querySelector: function () { return null; } };' > "$FAKE_PAGE"
  outcome=$(FAKE_MODE=node CASE_PROBE='sheet-cells.js A1' CASE_MATCH_1='^A1' in_run_sh probe_outcome)
  [ "$outcome" = "probe-failed | probe: PROBE-ERROR no editor in the page" ] || return 1
  cat > "$FAKE_PAGE" <<'EOF'
var editor = { asc_HaveFields: function () { return true; } };
var frame = { contentWindow: { Asc: { editor: editor } } };
var document = { querySelector: function () { return frame; } };
EOF
  outcome=$(FAKE_MODE=node CASE_PROBE='sheet-cells.js A1' CASE_MATCH_1='^A1' in_run_sh probe_outcome)
  [ "$outcome" = "probe-failed | probe: PROBE-ERROR no wb in the page: this probe was written for another sdkjs" ]
}

# fonts.js on a page with two families, one of which draws the smiling face.
test_fonts_probe() {
  cat > "$FAKE_PAGE" <<'EOF'
var picker = { getFontBySymbol: function (code) { return code === 0x263A ? "Liberation Sans" : ""; } };
var fonts = { g_font_infos: [{ Name: "Liberation Sans" }, { Name: "Carlito" }], FontPickerByCharacter: picker };
var frame = { contentWindow: { Asc: { editor: {} }, AscFonts: fonts } };
var document = { querySelector: function () { return frame; } };
EOF
  local outcome
  outcome=$(FAKE_MODE=node CASE_PROBE='fonts.js U+263A U+1F44D family:EOLite+Emoji family:Carlito' \
    CASE_MATCH_1='^drawn\.U\+263A=yes$' CASE_MATCH_2='^family\.Carlito=listed$' in_run_sh probe_outcome)
  [ "$outcome" = "state-as-expected | state: 9 lines" ] || return 1
  grep -qx 'pick.U+1F44D=none' "$T/case/state.txt" || return 1
  grep -qx 'drawn.U+1F44D=no' "$T/case/state.txt" || return 1
  grep -qx 'family.EOLite Emoji=missing' "$T/case/state.txt"
}

# --- the structure of a PDF ----------------------------------------------------------

# A one-page PDF in Helvetica, which it does not embed, with the text
# "A", the character 1, for which Helvetica has no glyph, and "B".
make_pdf() {
  python3 - "$1" <<'EOF'
import sys

content = b'BT /F1 12 Tf 72 720 Td (A\001B) Tj ET'
objects = [
    b'<< /Type /Catalog /Pages 2 0 R >>',
    b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
    b'<< /Length %d >>\nstream\n%s\nendstream' % (len(content), content),
    b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
]
body = b'%PDF-1.4\n'
offsets = []
for number, text in enumerate(objects, 1):
    offsets.append(len(body))
    body += b'%d 0 obj\n%s\nendobj\n' % (number, text)
table = b'xref\n0 6\n0000000000 65535 f \n' + b''.join(b'%010d 00000 n \n' % offset for offset in offsets)
trailer = b'trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n' % len(body)
with open(sys.argv[1], 'wb') as out:
    out.write(body + table + trailer)
EOF
}

pdf_outcome() {
  check_pdf_structure "$1"
  echo "$OBSERVED | $DETAIL"
}

test_pdf_state() {
  local pdf=$T/glyphs.pdf
  make_pdf "$pdf" || return 1
  in_run_sh pdf_state "$pdf" "$T/pdf-state.txt" || return 1
  printf '%s\n' 'font=Helvetica type=Type 1 embedded=no subset=no unicode=no' 'fonts=1' 'fonts.not-embedded=1' \
    'glyphs=3' 'notdef=1' 'notdef.font=Helvetica 1' 'text=AB' > "$T/pdf-wanted.txt"
  diff "$T/pdf-wanted.txt" "$T/pdf-state.txt"
}

# The text of that PDF is "AB": only its structure tells the glyph 0.
test_pdf_structure_outcomes() {
  local pdf=$T/glyphs.pdf outcome
  make_pdf "$pdf" || return 1
  outcome=$(CASE_MATCH_1='^text=AB$' CASE_MATCH_2='^glyphs=3$' in_run_sh pdf_outcome "$pdf")
  [ "$outcome" = "exported-as-expected | exported $(wc -c < "$pdf") bytes" ] || return 1
  outcome=$(CASE_MATCH_1='^notdef=0$' CASE_MATCH_2='^fonts\.not-embedded=0$' in_run_sh pdf_outcome "$pdf")
  [[ $outcome == "exported-missing-content | "*'not found: ^notdef=0$, ^fonts\.not-embedded=0$' ]] || return 1
  outcome=$(in_run_sh pdf_outcome "$pdf")
  [[ $outcome == "bad-case-file | "*"pdf-structure needs a match_N" ]] || return 1
  echo 'PK not a pdf' > "$T/not.pdf"
  outcome=$(CASE_MATCH_1='^notdef=0$' in_run_sh pdf_outcome "$T/not.pdf")
  [[ $outcome == "exported-not-pdf | "* ]]
}

# The table of pdffonts, with a name that has spaces and each kind of type.
test_pdf_font_table() {
  mkdir -p "$T/bin"
  cat > "$T/bin/pdffonts" <<'EOF'
#!/bin/bash
cat <<'TABLE'
name                                 type              encoding         emb sub uni object ID
------------------------------------ ----------------- ---------------- --- --- --- ---------
BAAAAA+Liberation Sans               CID TrueType      Identity-H       yes yes yes     12  0
CAAAAA+Unifont Upper                 CID Type 0C       Identity-H       yes yes yes     30  0
A Font With A Name Longer Than Its Column TrueType          WinAnsi          no  no  no       7  0
[none]                               Type 3            Custom           yes no  no       9  0
TABLE
EOF
  chmod +x "$T/bin/pdffonts"
  PATH=$T/bin:$PATH in_run_sh pdf_fonts any.pdf > "$T/fonts.txt" || return 1
  printf '%s\n' 'font=Liberation Sans type=CID TrueType embedded=yes subset=yes unicode=yes' \
    'font=Unifont Upper type=CID Type 0C embedded=yes subset=yes unicode=yes' \
    'font=A Font With A Name Longer Than Its Column type=TrueType embedded=no subset=no unicode=no' \
    'font=[none] type=Type 3 embedded=yes subset=no unicode=no' > "$T/fonts-wanted.txt"
  diff "$T/fonts-wanted.txt" "$T/fonts.txt" || return 1
  # A row that does not read fails the whole table.
  echo 'echo; echo; echo "not a row of the table"' > "$T/bin/pdffonts"
  ! PATH=$T/bin:$PATH in_run_sh pdf_fonts any.pdf >/dev/null
}

# --- the validators and the second readers of a saved package -------------------------

# Stand-ins for the validators: ooxml-validator prints FAKE_OOXML, odfvalidator
# prints FAKE_ODF and exits FAKE_ODF_EXIT.
make_fake_validators() {
  mkdir -p "$T/validators/bin"
  cat > "$T/validators/bin/ooxml-validator" <<'EOF2'
#!/bin/sh
echo "$*" > "$FAKE_OOXML.args"
cat "$FAKE_OOXML"
EOF2
  cat > "$T/validators/bin/odfvalidator" <<'EOF2'
#!/bin/sh
cat "$FAKE_ODF"
exit "${FAKE_ODF_EXIT:-0}"
EOF2
  chmod +x "$T/validators/bin/"*
  echo '[]' > "$T/ooxml.json"
  : > "$T/odf.txt"
}

# make_package FILE PART=TEXT...: a stored ZIP with those parts.
make_package() {
  python3 - "$@" <<'EOF2'
import sys
import zipfile
with zipfile.ZipFile(sys.argv[1], 'w') as package:
    for item in sys.argv[2:]:
        name, _, text = item.partition('=')
        package.writestr(name, text)
EOF2
}

make_docx() {
  make_package "$1" '[Content_Types].xml=<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>' \
    '_rels/.rels=<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>' \
    "word/document.xml=${2:-<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>Harness75</w:t></w:r></w:p></w:body></w:document>}"
}

make_ods() {
  make_package "$1" 'mimetype=application/vnd.oasis.opendocument.spreadsheet' \
    'META-INF/manifest.xml=<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"/>' \
    "content.xml=${2:-<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\"><office:body><office:spreadsheet><table:table><table:table-row><table:table-cell office:value=\"1234.5\" office:value-type=\"float\"><text:p>1234.5</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>}"
}

# in_check_sh COMMAND...: runs COMMAND with the functions of run.sh, the
# validators of CHECK_VALIDATORS (the stand-ins by default) and a case made of
# CASE_CHECK, CASE_VALIDATE and CASE_MATCH_1 to CASE_MATCH_3.
in_check_sh() {
  (
    . "$HARNESS/run.sh"
    HARNESS_VALIDATORS=${CHECK_VALIDATORS-$T/validators}
    HARNESS_PLATFORM=${CHECK_PLATFORM:-linux}
    declare -A CASE=()
    CASE[check]=${CASE_CHECK:-zip-match}
    [ -n "${CASE_VALIDATE:-}" ] && CASE[validate]=$CASE_VALIDATE
    [ -n "${CASE_MATCH_1:-}" ] && CASE[match_1]=$CASE_MATCH_1
    [ -n "${CASE_MATCH_2:-}" ] && CASE[match_2]=$CASE_MATCH_2
    [ -n "${CASE_MATCH_3:-}" ] && CASE[match_3]=$CASE_MATCH_3
    "$@"
  )
}

# Prints "OBSERVED | DETAIL" once the saved FILE is judged.
saved_outcome() {
  check_saved "$1" ""
  echo "$OBSERVED | $DETAIL"
}

# One finding of OOXML-Validator that known.tsv has.
known_ooxml_finding() {
  cat <<'EOF2'
[{"Description": "The element has incomplete content. List of possible elements expected: <http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes:bool>,<http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes:bstr>.", "Path": {"XPath": "/ap:Properties[1]/ap:HeadingPairs[1]/vt:vector[1]", "PartUri": "/docProps/app.xml"}, "Id": "Sch_IncompleteContentExpectingComplex", "ErrorType": "Schema"}]
EOF2
}

test_known_finding_passes() {
  local doc=$T/known/edit.docx outcome
  mkdir -p "$T/known"
  make_docx "$doc" || return 1
  known_ooxml_finding > "$T/ooxml.json"
  outcome=$(FAKE_OOXML=$T/ooxml.json CASE_VALIDATE=ooxml CASE_MATCH_1='word/document.xml Harness75' in_check_sh saved_outcome "$doc")
  [ "$outcome" = "saved-as-expected | validate ooxml: x2t-app-empty-vector x1" ] || { echo "     $outcome"; return 1; }
  grep -q $'\tknown\tx2t-app-empty-vector\t' "$T/known/validate.txt"
}

# OOXML-Validator stops at 1000 findings a file unless asked for all.
test_ooxml_asked_for_all() {
  local doc=$T/all/edit.docx
  mkdir -p "$T/all"
  make_docx "$doc" || return 1
  echo '[]' > "$T/all.json"
  FAKE_OOXML=$T/all.json python3 "$HARNESS/validators/validate.py" --tools "$T/validators" "$doc" > /dev/null || return 1
  [ "$(cat "$T/all.json.args")" = "$doc Microsoft365 --all" ] || { echo "     $(cat "$T/all.json.args")"; return 1; }
}

test_new_finding_fails() {
  local doc=$T/new/edit.docx outcome
  mkdir -p "$T/new"
  make_docx "$doc" || return 1
  echo '[{"Description": "The element has unexpected child element w:bogus.", "Path": {"XPath": "/w:document[1]", "PartUri": "/word/document.xml"}, "Id": "Sch_UnexpectedElementContentExpectingComplex", "ErrorType": "Schema"}]' > "$T/ooxml.json"
  outcome=$(FAKE_OOXML=$T/ooxml.json CASE_VALIDATE=ooxml CASE_MATCH_1='word/document.xml Harness75' in_check_sh saved_outcome "$doc")
  [ "$outcome" = "saved-invalid | new findings: /word/document.xml: The element has unexpected child element w:bogus." ] || { echo "     $outcome"; return 1; }
}

# A known message on another part, or in another format, is new.
test_known_entry_is_narrow() {
  local doc=$T/narrow/edit.docx
  mkdir -p "$T/narrow"
  make_docx "$doc" || return 1
  known_ooxml_finding | sed 's|/docProps/app.xml|/docProps/custom.xml|' > "$T/ooxml.json"
  FAKE_OOXML=$T/ooxml.json python3 "$HARNESS/validators/validate.py" --tools "$T/validators" "$doc" > /dev/null 2>&1
  [ $? -eq 1 ] || return 1
  printf '%s\n' "$T/narrow.odt:  Error: element \"manifest:manifest\" is missing \"version\" attribute" > "$T/odf.txt"
  make_ods "$T/narrow/cells.ods" || return 1
  sed -i "s|$T/narrow.odt|$T/narrow/cells.ods/content.xml|" "$T/odf.txt"
  FAKE_ODF=$T/odf.txt FAKE_ODF_EXIT=2 python3 "$HARNESS/validators/validate.py" --tools "$T/validators" "$T/narrow/cells.ods" > /dev/null 2>&1
  [ $? -eq 1 ]
}

# A file that is not a whole package is new whatever the validator says.
test_broken_package_fails() {
  local doc=$T/broken/edit.docx out
  mkdir -p "$T/broken"
  make_docx "$doc" || return 1
  head -c 100 "$doc" > "$T/broken/cut.docx"
  out=$(FAKE_OOXML=$T/ooxml.json python3 "$HARNESS/validators/validate.py" --tools "$T/validators" "$T/broken/cut.docx" 2>/dev/null)
  [ $? -eq 1 ] || return 1
  [[ $out == *$'\tnew\t-\tpackage\t-\t-\tunreadable\tnot a whole ZIP'* ]] || return 1
  make_package "$T/broken/parts.docx" 'word/document.xml=<x/>' || return 1
  out=$(FAKE_OOXML=$T/ooxml.json python3 "$HARNESS/validators/validate.py" --tools "$T/validators" "$T/broken/parts.docx" 2>/dev/null)
  [[ $out == *$'\tunreadable\tno [Content_Types].xml, _rels/.rels' ]]
}

# odfvalidator says Fatal, and exits 0, for a package it cannot read.
test_odf_fatal_fails() {
  local out
  make_ods "$T/fatal.ods" || return 1
  echo "$T/fatal.ods:  Fatal: The ODF package shall be a ZIP file!" > "$T/odf.txt"
  out=$(FAKE_ODF=$T/odf.txt python3 "$HARNESS/validators/validate.py" --tools "$T/validators" "$T/fatal.ods" 2>/dev/null)
  [ $? -eq 1 ] || return 1
  [[ $out == *$'\tnew\t-\todf\t-\t-\tunreadable\tThe ODF package shall be a ZIP file!' ]]
}

test_no_validator() {
  local doc=$T/none/cells.ods outcome
  mkdir -p "$T/none"
  make_ods "$doc" || return 1
  outcome=$(CHECK_VALIDATORS=$T/no-validators CASE_VALIDATE=odf CASE_MATCH_1='content.xml 1234.5' in_check_sh saved_outcome "$doc")
  [[ $outcome == "no-validator | "*"no $T/no-validators/bin/odfvalidator"* ]] || { echo "     $outcome"; return 1; }
  # The validators run on Linux only: elsewhere the check alone judges.
  outcome=$(CHECK_PLATFORM=macos CHECK_VALIDATORS=$T/no-validators CASE_VALIDATE=odf CASE_MATCH_1='content.xml 1234.5' in_check_sh saved_outcome "$doc")
  [ "$outcome" = "saved-as-expected | validate: not run on macos" ] || { echo "     $outcome"; return 1; }
  outcome=$(CASE_VALIDATE=ooxml CASE_MATCH_1='content.xml 1234.5' in_check_sh saved_outcome "$doc")
  [ "$outcome" = "bad-case-file | validate = ooxml for a .ods" ]
}

test_zip_xpath() {
  local doc=$T/xpath/cells.ods outcome
  mkdir -p "$T/xpath"
  make_ods "$doc" || return 1
  outcome=$(CASE_CHECK=zip-xpath CASE_MATCH_1="content.xml .//table:table-row[1]/table:table-cell[1][@office:value-type='float'][@office:value='1234.5']" \
    CASE_MATCH_2="content.xml .//table:table-cell/text:p[.='1234.5']" in_check_sh saved_outcome "$doc")
  [ "$outcome" = "saved-as-expected | " ] || { echo "     $outcome"; return 1; }
  outcome=$(CASE_CHECK=zip-xpath CASE_MATCH_1="content.xml .//table:table-cell[@office:value='99']" in_check_sh saved_outcome "$doc")
  [ "$outcome" = "saved-missing-content | not found: content.xml .//table:table-cell[@office:value='99']" ] || { echo "     $outcome"; return 1; }
  outcome=$(CASE_CHECK=zip-xpath CASE_MATCH_1="content.xml .//q:cell" in_check_sh saved_outcome "$doc")
  [[ $outcome == "xpath-failed | bad path"* ]] || { echo "     $outcome"; return 1; }
  outcome=$(CASE_CHECK=zip-xpath CASE_MATCH_1="styles.xml .//table:table" in_check_sh saved_outcome "$doc")
  [ "$outcome" = "xpath-failed | no part styles.xml" ]
}

has_openpyxl() {
  local CHECK_VALIDATORS
  CHECK_VALIDATORS=$(real_validators)
  "$(in_check_sh model_python)" -c 'import openpyxl' 2>/dev/null
}

test_xlsx_model() {
  local doc=$T/model/cells.xlsx outcome CHECK_VALIDATORS
  CHECK_VALIDATORS=$(real_validators)
  mkdir -p "$T/model"
  python3 "$HARNESS/gen/mkxlsx.py" "$doc" || return 1
  outcome=$(CASE_CHECK=xlsx-model CASE_MATCH_1='^A1\.value=1234\.5$' CASE_MATCH_2='^B1\.format=#,##0\.00$' \
    CASE_MATCH_3='^C1\.value=2026-03-05T00:00:00$' in_check_sh saved_outcome "$doc")
  [ "$outcome" = "saved-as-expected | " ] || { echo "     $outcome"; return 1; }
  outcome=$(CASE_CHECK=xlsx-model CASE_MATCH_1='^A2\.value=Harness75$' in_check_sh saved_outcome "$doc")
  [ "$outcome" = 'saved-missing-content | not found: ^A2\.value=Harness75$' ] || { echo "     $outcome"; return 1; }
  head -c 200 "$doc" > "$T/model/cut.xlsx"
  outcome=$(CASE_CHECK=xlsx-model CASE_MATCH_1='^A1' in_check_sh saved_outcome "$T/model/cut.xlsx")
  [[ $outcome == "model-failed | openpyxl cannot read"* ]] || { echo "     $outcome"; return 1; }
}

# The real validators, when install.sh put them in $HARNESS_VALIDATORS: a
# document whose main part is not XML is new for each of them.
real_validators() { echo "${HARNESS_VALIDATORS:-$HOME/eol-validators}"; }

has_real_validators() {
  [ -x "$(real_validators)/bin/ooxml-validator" ] && [ -x "$(real_validators)/bin/odfvalidator" ]
}

test_real_validators_fail_broken_files() {
  local out
  mkdir -p "$T/real"
  make_docx "$T/real/text.docx" 'not XML' || return 1
  make_ods "$T/real/text.ods" 'not XML' || return 1
  out=$(python3 "$HARNESS/validators/validate.py" --tools "$(real_validators)" "$T/real/text.docx" "$T/real/text.ods")
  [ $? -eq 1 ] || { echo "     $out"; return 1; }
  grep -q "^$T/real/text.docx"$'\tnew' <<< "$out" || { echo "     no new finding for the docx: $out"; return 1; }
  grep -q "^$T/real/text.ods"$'\tnew' <<< "$out" || { echo "     no new finding for the ods: $out"; return 1; }
}

# Every line of known.tsv reads, and the lines of one cause give one reason.
test_known_list() {
  python3 - "$HARNESS/validators/known.tsv" <<'EOF2'
import sys
sys.path.insert(0, sys.argv[1].rsplit('/', 1)[0])
import validate
entries = validate.read_known(sys.argv[1])
reasons = {}
assert entries, 'no entry'
for entry in entries:
    assert reasons.setdefault(entry['cause'], entry['reason']) == entry['reason'], entry['cause']
    assert entry['tool'] in ('ooxml', 'odf'), entry['tool']
    assert entry['reason'], entry['cause']
EOF2
}

# A case with validate saves a package of that format, and the cases judged by
# the second readers are for Linux alone.
test_validate_cases() {
  local file check validate input
  for file in "$HARNESS"/cases/*.toml; do
    check=$(sed -n -E 's/^check = "(.*)"$/\1/p' "$file")
    validate=$(sed -n -E 's/^validate = "(.*)"$/\1/p' "$file")
    # The file the check reads: the one Save As or Export writes, else the input.
    input=$(sed -n -E 's/^save_as = "(.*)"$/\1/p' "$file")
    [ -n "$input" ] || input=$(sed -n -E 's/^input = "(.*)"$/\1/p' "$file")
    if [ "$check" = xlsx-model ] || [ "$check" = zip-xpath ]; then
      grep -q '^platforms = "linux"$' "$file" || { echo "     $file: not for linux alone"; return 1; }
    fi
    [ -n "$validate" ] || continue
    [[ $check =~ ^(zip-match|xlsx-model|zip-xpath)$ ]] || { echo "     $file: validate with check $check"; return 1; }
    [ "$(in_check_sh validator_of "$input")" = "$validate" ] || { echo "     $file: validate $validate for $input"; return 1; }
  done
}

# --- the checks of upgrade.sh, with the app replaced by stubs -------------------------

# in_upgrade_sh LOSE COMMAND...: runs COMMAND with the functions of upgrade.sh
# in a round that removes the LOSE part of the state, then prints
# "unexpected=N" and the checks it recorded, one per line.
in_upgrade_sh() {
  local lose=$1
  shift
  (
    . "$HARNESS/upgrade.sh"
    sleep() { :; }
    log() { :; }
    LOSE=$lose
    OUT=$T/upgrade-${lose:-keep}
    mkdir -p "$OUT"
    CHECKS=()
    UNEXPECTED=0
    "$@"
    echo "unexpected=$UNEXPECTED"
    printf '%s\n' "${CHECKS[@]}"
  )
}

# The new version never gets a window.
start_that_fails() {
  inspector_env() { :; }
  launch_app() { return 1; }
  check_start_screen
}

has_check() { grep -q "\"check\": \"$2\", \"ok\": $3," "$1"; }

# A new version that does not start fails the round, lose-recover included,
# where the checks of recovery are expected to fail anyway.
test_upgrade_start_failed() {
  local out=$T/start-failed.txt name
  in_upgrade_sh recover start_that_fails > "$out"
  grep -q '^unexpected=0$' "$out" && return 1
  for name in started recover-offered recover-text recent-kept setting-kept log-in-cache; do
    has_check "$out" "$name" false || return 1
  done
}

# Git Bash on Windows gives Python its own form of a path it names in an
# argument, not one written inside a file.
native_path() {
  command -v cygpath >/dev/null || { echo "$1"; return; }
  cygpath -m "$1"
}

# write_recent_store PATH...: recent-files.json of the new version with these
# entries, in this order.
write_recent_store() {
  local dir path entries=""
  dir=$(config_dir_of "$TO_ID")
  mkdir -p "$dir"
  for path in "$@"; do
    entries+="{\"path\": $(json_str "$(native_path "$path")"), \"opened_at\": 1},"
  done
  printf '{"enabled": true, "files": [%s]}' "${entries%,}" > "$dir/recent-files.json"
}

# The new version starts, offers the killed document and finds the entries
# of $STORE in its recent files. Recover, as Save As or an open of recent-a
# would, puts recent-a.docx back in the list. The documents of the round:
# its log says the editor got three recent files whenever it opens one.
start_with_recent_files() {
  local name
  XDG_CONFIG_HOME=$T/config-$1
  XDG_CACHE_HOME=$T/cache
  TO_ID=org.euro-office.lite
  mkdir -p "$T/docs"
  for name in recent-a recent-b killed; do
    : > "$T/docs/$name.docx"
  done
  DOC_A=$T/docs/recent-a.docx
  DOC_B=$T/docs/recent-b.docx
  DOC_KILLED=$T/docs/killed.docx
  case $1 in
    all) write_recent_store "$DOC_KILLED" "$DOC_B" "$DOC_A" ;;
    without-a) write_recent_store "$DOC_KILLED" "$DOC_B" ;;
  esac
  inspector_env() { :; }
  launch_app() {
    printf '%s\n' '[RECOVER] candidates=1' '[RECENT] editor list sent: entries=3' > "$2"
    echo 4242
  }
  wait_open() { echo ready; }
  recovered_text() {
    write_recent_store "$DOC_A" "$DOC_KILLED" "$DOC_B"
    OBSERVED=state-as-expected
  }
  instance_log() { echo "$(cache_root)/org.euro-office.lite/tmp/js-debug-1-$1.log"; }
  screenshot() { :; }
  dismiss_dialogs() { :; }
  close_app() { echo closed; }
  check_start_screen
}

# Only recent-a.docx is lost: Recover and an open put it back, so the recent
# files are read before either.
test_upgrade_recent_partial_loss() {
  local out=$T/recent-without-a.txt
  in_upgrade_sh "" start_with_recent_files without-a > "$out"
  has_check "$out" recent-kept false || return 1
  grep -q '"detail": "[^"]*missing: recent-a.docx"' "$out" || return 1
  out=$T/recent-all.txt
  in_upgrade_sh "" start_with_recent_files all > "$out"
  has_check "$out" recent-kept true || return 1
  grep -q '^unexpected=0$' "$out"
}

# --- the fake desktop portal -----------------------------------------------------

# The checks of portal/test_fake_portal.py, each a line of its own. With Xvfb
# and the GTK 3 of python3-gi, the file chooser checks run on a display of
# their own; without them they are left out and said so.
# free_display: the first display from :97 up that no X server has taken.
free_display() {
  local n=97
  while [ -e "/tmp/.X$n-lock" ]; do
    n=$(( n + 1 ))
  done
  echo ":$n"
}

test_fake_portal() {
  local display xvfb="" code
  display=$(free_display)
  if command -v Xvfb >/dev/null && python3 -c 'import gi; gi.require_version("Gtk", "3.0")' 2>/dev/null; then
    Xvfb "$display" -screen 0 800x600x24 >/dev/null 2>&1 &
    xvfb=$!
    sleep 1
  else
    echo "     no Xvfb or no GTK 3 for python3: the GTK checks are left out"
    display=""
  fi
  python3 -I "$HARNESS/portal/test_fake_portal.py" "$T/portal" ${display:+--display "$display"} > "$T/portal.txt"
  code=$?
  [ -n "$xvfb" ] && kill "$xvfb" 2>/dev/null
  sed 's/^/     /' "$T/portal.txt"
  return "$code"
}

# in_portal_case KEY=VALUE... -- COMMAND...: COMMAND with the functions of
# run.sh, a case of those keys, a portal log in $T and no waiting.
in_portal_case() {
  (
    . "$HARNESS/run.sh"
    sleep() { :; }
    wait_for() { shift; "$@"; }
    declare -A CASE=()
    while [ "$1" != -- ]; do
      CASE[${1%%=*}]=${1#*=}
      shift
    done
    shift
    PORTAL_LOG=$T/portal-case.log
    "$@"
  )
}

# Every case with a dialog key is for Linux alone and reads.
test_portal_cases_are_for_linux() {
  local file
  for file in "$HARNESS"/cases/*.toml; do
    grep -Eq '^(dialog|portal_[a-z_]+) = ' "$file" || continue
    grep -q '^platforms = "linux"$' "$file" || { echo "     $file: not for linux alone"; return 1; }
    grep -q '^dialog = "portal-mock"$' "$file" || { echo "     $file: portal keys without dialog"; return 1; }
  done
}

test_portal_case_errors() {
  local said
  said=$(in_portal_case dialog=gtk -- portal_case_error)
  [ "$said" = "dialog = gtk: only portal-mock is known" ] || return 1
  said=$(in_portal_case dialog=portal-mock portal_response=maybe -- portal_case_error)
  [ "$said" = "portal_response = maybe" ] || return 1
  said=$(in_portal_case dialog=portal-mock portal_delay_ms=2s -- portal_case_error)
  [ "$said" = "portal_delay_ms = 2s" ] || return 1
  said=$(in_portal_case dialog=portal-mock -- portal_case_error)
  [ -z "$said" ] || return 1
  # A case without the key is none of its business.
  [ -z "$(in_portal_case -- portal_case_error)" ]
}

# The method each action waits for, and the file its portal answers with.
test_portal_methods() {
  [ "$(in_portal_case action=start-open-dialog -- dialog_method)" = FileChooser.OpenFile ] || return 1
  [ "$(in_portal_case action=open-export-pdf -- dialog_method)" = FileChooser.SaveFile ] || return 1
  [ "$(in_portal_case action=open-save-as -- dialog_method)" = FileChooser.SaveFile ] || return 1
  [ "$(in_portal_case action=open-print-twice -- dialog_method)" = Print.PreparePrint ] || return 1
  [ "$(in_portal_case action=start-open-dialog -- portal_pick /c/a.docx)" = /c/a.docx ] || return 1
  [ "$(in_portal_case action=open-export-pdf -- portal_pick /c/a.docx)" = /c/exported.pdf ] || return 1
  [ "$(in_portal_case action=open-save-as save_as=b.odt -- portal_pick /c/a.docx)" = /c/b.odt ] || return 1
  [ "$(in_portal_case action=start-probe -- dialog_method)" = FileChooser.OpenFile ] || return 1
  # portal_file wins, and "." is the folder of the case.
  [ "$(in_portal_case action=start-probe portal_file=. -- portal_pick /c/a.docx)" = /c ] || return 1
  [ "$(in_portal_case action=open-export-pdf portal_file=x.pdf -- portal_pick /c/a.docx)" = /c/x.pdf ]
}

# A case puts default-folders.json back as it found it: the same bytes, or
# no file.
test_portal_user_files() {
  local config=$T/config-folders dir=$T/case-folders
  mkdir -p "$config" "$dir"
  echo '{"documents":"/before"}' > "$config/default-folders.json"
  CONFIG_DIR=$config in_portal_case -- eval '
    keep_user_files "'"$dir"'"; echo changed > "$CONFIG_DIR/default-folders.json"; put_back_user_files "'"$dir"'"'
  [ "$(cat "$config/default-folders.json")" = '{"documents":"/before"}' ] || return 1
  rm -f "$config/default-folders.json"
  CONFIG_DIR=$config in_portal_case -- eval '
    keep_user_files "'"$dir"'"; echo new > "$CONFIG_DIR/default-folders.json"; put_back_user_files "'"$dir"'"'
  [ ! -e "$config/default-folders.json" ]
}

# A case with new_document_format writes the setting before the app starts
# and puts the user's back after it.
test_new_document_format_setting() {
  local config=$T/config-format dir=$T/case-format
  mkdir -p "$config" "$dir"
  echo '{"format": "ooxml"}' > "$config/new-document-format.json"
  CONFIG_DIR=$config in_portal_case new_document_format=odf -- eval '
    case_sets_user_files || exit 1
    keep_user_files "'"$dir"'"; write_case_settings
    grep -q "\"odf\"" "$CONFIG_DIR/new-document-format.json" || exit 1
    put_back_user_files "'"$dir"'"' || return 1
  [ "$(cat "$config/new-document-format.json")" = '{"format": "ooxml"}' ] || return 1
  in_portal_case -- eval 'case_sets_user_files' && return 1
  return 0
}

# The name typed into the dialog: save_as_typed, beside the file expected.
test_typed_save_path() {
  [ "$(in_portal_case save_as_typed=saved -- typed_save_path /c/saved.odt)" = /c/saved ] || return 1
  [ "$(in_portal_case -- typed_save_path /c/saved.odt)" = /c/saved.odt ]
}

# A GTK dialog where the portal was expected: portal-not-used, not the
# outcome of a missing dialog.
test_portal_not_used() {
  local said
  said=$(in_portal_case dialog=portal-mock -- eval 'has_dialog() { return 0; }; dialogs_of() { echo "7 Save File"; }; dialog_missing export-no-dialog 1; echo "$OBSERVED | $DETAIL"')
  [ "$said" = "portal-not-used | dialog of GTK: 'Save File'" ] || return 1
  said=$(in_portal_case -- eval 'has_dialog() { return 0; }; dialog_missing export-no-dialog 1; echo "$OBSERVED"')
  [ "$said" = export-no-dialog ]
}

# no_file_outcome GONE ASKED FILE: the outcome of kept_without_file when the
# app is gone after the answer (GONE: yes, no or after the second), asks
# the portal again (ASKED: yes or no) and FILE exists or not.
no_file_outcome() {
  local gone=$1 asked=$2 file=$T/no-file/written.pdf
  rm -rf "$T/no-file"
  mkdir -p "$T/no-file"
  [ "$3" = yes ] && : > "$file"
  printf 'response FileChooser.SaveFile code=0 uris=\nresponse FileChooser.SaveFile code=0 uris=\n' > "$T/portal-case.log"
  echo "[JS] last line" > "$T/no-file/app.log"
  GONE=$gone ASKED=$asked in_portal_case dialog=portal-mock action=open-export-pdf portal_response=empty -- eval '
    ANSWERS=0
    process_gone() { [ "$GONE" = yes ] || { [ "$GONE" = after-second ] && [ "$ANSWERS" -gt 0 ]; }; }
    ask_until_dialog() { ANSWERS=1; [ "$ASKED" = yes ] && [ "$GONE" != yes ]; }
    windows_report() { echo "Euro-Office Lite; "; }
    kept_without_file 1 "'"$file"'" "'"$T/no-file/app.log"'"
    echo "$OBSERVED"'
}

test_no_file_outcomes() {
  [ "$(no_file_outcome no yes no)" = kept-without-file ] || return 1
  [ "$(no_file_outcome yes yes no)" = crashed-without-file ] || return 1
  [ "$(no_file_outcome after-second yes no)" = crashed-without-file ] || return 1
  [ "$(no_file_outcome no no no)" = stuck-without-file ] || return 1
  [ "$(no_file_outcome no yes yes)" = wrote-without-file ]
}

# An Open answered with no file that opened a document all the same.
test_no_file_open() {
  local said
  echo 'Document ready' > "$T/opened.log"
  : > "$T/portal-case.log"
  said=$(in_portal_case dialog=portal-mock action=start-open-dialog portal_response=cancel -- eval '
    process_gone() { return 1; }; ask_until_dialog() { return 0; }
    kept_without_file 1 /nowhere "'"$T/opened.log"'"; echo "$OBSERVED"')
  [ "$said" = opened-without-file ]
}

# print_outcome APP-LOG-LINE PORTAL-LINES: the outcome of print_cancelled.
print_outcome() {
  echo "$1" > "$T/print-app.log"
  printf '%s' "$2" > "$T/portal-case.log"
  in_portal_case dialog=portal-mock action=open-print portal_response=cancel -- eval '
    print_cancelled "'"$T/print-app.log"'"; echo "$OBSERVED"'
}

test_print_cancel_outcomes() {
  local cancelled='[PRINT] system dialog: Ok(Cancelled)'
  [ "$(print_outcome "$cancelled" '')" = print-cancelled ] || return 1
  [ "$(print_outcome "$cancelled" $'call Print.Print title=x\n')" = printed-after-cancel ] || return 1
  [ "$(print_outcome "$cancelled" $'call OpenURI.OpenFile sender=:1.2\n')" = viewer-after-cancel ] || return 1
  [ "$(print_outcome '[PRINT] system dialog: Ok(Printed)' '')" = print-cancel-not-logged ]
}

# Accepted, with no Print call: print-not-sent; with one but no file:
# print-empty.
test_print_accept_outcomes() {
  local said
  mkdir -p "$T/printing"
  rm -f "$T/printing/printed.pdf"
  : > "$T/portal-case.log"
  said=$(in_portal_case dialog=portal-mock action=open-print -- eval '
    printed_by_portal "'"$T/printing"'" /dev/null; echo "$OBSERVED"')
  [ "$said" = print-not-sent ] || return 1
  echo 'call Print.Print title=x token=7 bytes=0' > "$T/portal-case.log"
  said=$(in_portal_case dialog=portal-mock action=open-print -- eval '
    printed_by_portal "'"$T/printing"'" /dev/null; echo "$OBSERVED"')
  [ "$said" = print-empty ]
}

# The other process has the right binary and appears first. A failed
# launch must never offer it to the caller for cleanup.
test_layout_pid() (
  . "$HARNESS/run.sh"
  local other owned found
  APP_BIN=$(command -v sleep)
  HOME="$T/other" "$APP_BIN" 15 &
  other=$!
  HOME="$T/layout" "$APP_BIN" 15 &
  owned=$!
  trap 'kill "$owned" "$other" 2>/dev/null || true' EXIT
  wait_for 3 layout_owns_pid "$owned" "$T/layout" || return 1
  pgrep() { printf '%s\n' "$other" "$owned"; }
  launch_app() { return 1; }
  if found=$(launch_layout x y "$T/layout"); then return 1; fi
  [ "$found" = "$owned" ] || return 1
  end_process "$found" || return 1
  if found=$(launch_layout x y "$T/layout"); then return 1; fi
  [ -z "$found" ] && kill -0 "$other"
)

make_fake_inspector
make_fake_validators

check "every script parses" test_syntax
check "a failed Layout restart isolates the process of its own profile" test_layout_pid
check "ci/eo-inspect.py reads the frames that come with the handshake" test_inspector_reads_frames
check "fetch_release.py leaves no file whose digest is not the release's" test_fetch_release_digest
check_with node "every probe is JavaScript inside its expression" test_probes_parse
check_with node "Layout: stable fields, wrong values, obstruction and flicker" node "$HARNESS/test-word-layout.mjs"
check "every case with a probe is for Linux alone and names probes that exist" test_probe_cases_are_for_linux
check "a probe whose matches are all there: state-as-expected" test_state_as_expected
check "a match that is not there: state-mismatch, named" test_state_mismatch
check "a probe that throws: probe-failed with its reason" test_probe_error_fails
check "an inspector that names no page: probe-failed" test_no_page_fails
check "no inspector script: no-inspector" test_no_inspector
check "a probe without a match_N: bad-case-file" test_probe_needs_a_match
check "a probe file that is not there: probe-failed" test_missing_probe_file
check "a do that answers OK goes on" test_do_ok
check "a do that throws: do-failed with its reason" test_do_error_fails
check "a do the inspector never ran: probe-failed" test_do_without_page_is_a_probe_failure
check "the dialog of the case is the first whose text has its dialog_match" test_dialog_of_the_case
check "the assertion the app aborted on is noted" test_app_abort_is_noted
check_with node "the Got it of the tip of a presentation is pressed" test_tip_closed_in_a_presentation
check_with node "no tip, or a tip with another button: nothing pressed, and said" test_no_tip_or_another_button
check "a document that is not a presentation is not asked for the tip" test_no_tip_outside_a_presentation
check "the cases that edit a presentation start with the inspector" test_presentation_edits_start_with_the_inspector
check "PPTX slide move: independent comment and link controls" python3 "$HARNESS/test_pptx_move.py"
check_with node "a probe on a page without what it reads says what is missing" test_probe_names_what_is_missing
check_with node "fonts.js: families, picks and drawn" test_fonts_probe
check_with "pdffonts mutool pdftotext" "the state of a PDF: fonts, glyph 0 and text" test_pdf_state
check_with "pdffonts mutool pdftotext" "pdf-structure: its outcomes" test_pdf_structure_outcomes
check "the table of pdffonts reads from its right end" test_pdf_font_table
check "validators: a known finding does not fail the case" test_known_finding_passes
check "validators: a new finding fails the case, named" test_new_finding_fails
check "validators: OOXML-Validator is asked for every finding" test_ooxml_asked_for_all
check "validators: a known message on another part or format is new" test_known_entry_is_narrow
check "validators: a cut or partless package is new" test_broken_package_fails
check "validators: a Fatal of odfvalidator is new" test_odf_fatal_fails
check "validators: none installed, another system, another format" test_no_validator
check "validators: every known line reads, and one cause gives one reason" test_known_list
check "validators: cases with validate save that format; second readers are for Linux" test_validate_cases
check "zip-xpath: found, not found, a bad path, a missing part" test_zip_xpath
if has_openpyxl; then
  check "xlsx-model: found, not found, a cut file" test_xlsx_model
elif [ -x "$(real_validators)/bin/python" ]; then
  check "xlsx-model: installed validator must import openpyxl" has_openpyxl
else
  SKIPPED=$(( SKIPPED + 1 ))
  echo "skip xlsx-model (no openpyxl)"
fi
if has_real_validators; then
  check "validators: the real ones find a docx and an ods whose main part is not XML" test_real_validators_fail_broken_files
else
  SKIPPED=$(( SKIPPED + 1 ))
  echo "skip the real validators (none in $(real_validators))"
fi
check "upgrade.sh: a new version that does not start fails the round" test_upgrade_start_failed
check "upgrade.sh: recent-kept sees one recent file lost, before Recover adds it back" test_upgrade_recent_partial_loss
check_with "dbus-daemon" "the fake portal: bus, protocol and GTK" test_fake_portal
check "every case with portal keys is for Linux alone and has dialog = portal-mock" test_portal_cases_are_for_linux
check "portal keys that do not read: bad-case-file with the reason" test_portal_case_errors
check "each action waits for its method of the portal and answers its file" test_portal_methods
check "a GTK dialog instead of the portal: portal-not-used" test_portal_not_used
check "a portal case leaves default-folders.json as it found it" test_portal_user_files
check "a case that sets the format of new documents puts the user's back" test_new_document_format_setting
check "the name typed into the dialog is save_as_typed when the case has one" test_typed_save_path
check "an answer with no file: kept, crashed, stuck or written" test_no_file_outcomes
check "an Open answered with no file that opens all the same: opened-without-file" test_no_file_open
check "a cancelled print: print-cancelled, unless the app prints or opens a viewer" test_print_cancel_outcomes
check "an accepted print with no Print, or an empty one: print-not-sent, print-empty" test_print_accept_outcomes

echo "$PASSED passed, $FAILED failed, $SKIPPED skipped"
[ "$FAILED" -eq 0 ]
