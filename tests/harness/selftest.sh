#!/bin/bash
# selftest.sh: checks, without the app, the parts of run.sh that ask the page
# for its state and read the structure of a PDF, fetch_release.py, and the
# checks of upgrade.sh with the app replaced by stubs. Needs bash 4 and python3;
# a check that needs node, pdffonts, mutool or pdftotext is skipped without it.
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
  python3 -c 'import ast, sys; ast.parse(open(sys.argv[1]).read())' "$HARNESS/evaluate.py"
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

make_fake_inspector

check "every script parses" test_syntax
check "ci/eo-inspect.py reads the frames that come with the handshake" test_inspector_reads_frames
check "fetch_release.py leaves no file whose digest is not the release's" test_fetch_release_digest
check_with node "every probe is JavaScript inside its expression" test_probes_parse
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
check_with node "a probe on a page without what it reads says what is missing" test_probe_names_what_is_missing
check_with node "fonts.js: families, picks and drawn" test_fonts_probe
check_with "pdffonts mutool pdftotext" "the state of a PDF: fonts, glyph 0 and text" test_pdf_state
check_with "pdffonts mutool pdftotext" "pdf-structure: its outcomes" test_pdf_structure_outcomes
check "the table of pdffonts reads from its right end" test_pdf_font_table
check "upgrade.sh: a new version that does not start fails the round" test_upgrade_start_failed
check "upgrade.sh: recent-kept sees one recent file lost, before Recover adds it back" test_upgrade_recent_partial_loss

echo "$PASSED passed, $FAILED failed, $SKIPPED skipped"
[ "$FAILED" -eq 0 ]
