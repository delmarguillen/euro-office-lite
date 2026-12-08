#!/bin/bash
# run.sh CASE|all [--deb FILE] [--previous FILE] [--control] [--screenshots] [--keep-display] [--out DIR]
#
# Runs harness cases against the installed app on an X display of its own
# (Xvfb + openbox) and writes OUT/result.json. CASE is one case, or several
# in one argument, separated by spaces. With --deb, installs that
# package first unless its binary is already the installed one. --previous is
# the .deb of an earlier version, unpacked and not installed, for the cases
# that run two versions at once; without it they are skipped. --control
# judges each case by its control_expect (what a build without the fix does).
# Exit status: 0 every case ok, 1 some case not ok, 2 the harness could not run.

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
. "$HERE/lib.sh"

SELECTION=""
DEB=""
# The .deb of an earlier version, and its binary once unpacked.
PREVIOUS_DEB=""
PREVIOUS_BIN=""
CONTROL=false
ALWAYS_SHOOT=false
KEEP_DISPLAY=false
OUT=""
# The script that speaks to the remote inspector, for evaluate.py.
HARNESS_INSPECT=${HARNESS_INSPECT:-$HERE/../../ci/eo-inspect.py}
# Where validators/install.sh put the validators and openpyxl.
HARNESS_VALIDATORS=${HARNESS_VALIDATORS:-$HOME/eol-validators}
export HARNESS_VALIDATORS

parse_args() {
  while [ $# -gt 0 ]; do
    case $1 in
      --deb) DEB=$2; shift ;;
      --previous) PREVIOUS_DEB=$2; shift ;;
      --control) CONTROL=true ;;
      --screenshots) ALWAYS_SHOOT=true ;;
      --keep-display) KEEP_DISPLAY=true ;;
      --out) OUT=$2; shift ;;
      -*) die "unknown option $1" ;;
      *) SELECTION=$1 ;;
    esac
    shift
  done
  [ -n "$SELECTION" ] || die "usage: run.sh CASE|all [--deb FILE] [--previous FILE] [--control] [--screenshots] [--keep-display] [--out DIR]"
  [ -n "$OUT" ] || OUT=${HARNESS_WORK:-$HOME/eol-harness-work}/run-$(date +%Y%m%d-%H%M%S)
}

selected_cases() {
  if [ "$SELECTION" != all ]; then
    echo "$SELECTION"
    return
  fi
  local f
  for f in "$HERE"/cases/*.toml; do
    basename "$f" .toml
  done
}

# --- case files: one key = "value" (or 'value') per line, comments with # ---------

declare -A CASE

read_case() {
  local file=$1 line
  CASE=()
  [ -f "$file" ] || { log "no case file $file"; return 1; }
  while IFS= read -r line || [ -n "$line" ]; do
    # A checkout with CRLF line endings must read the same.
    line=${line%$'\r'}
    [[ $line =~ ^[[:space:]]*(#.*)?$ ]] && continue
    if [[ $line =~ ^([a-z0-9_]+)[[:space:]]*=[[:space:]]*\"(.*)\"[[:space:]]*$ ]] ||
       [[ $line =~ ^([a-z0-9_]+)[[:space:]]*=[[:space:]]*\'(.*)\'[[:space:]]*$ ]]; then
      CASE[${BASH_REMATCH[1]}]=${BASH_REMATCH[2]}
      continue
    fi
    log "$file: cannot read line: $line"
    return 1
  done < "$file"
}

case_value() { echo "${CASE[$1]:-}"; }

case_matches() {
  local key
  for key in $(printf '%s\n' "${!CASE[@]}" | sort -V); do
    [[ $key == match_* ]] && echo "${CASE[$key]}"
  done
}

expected_outcome() {
  local control
  control=$(case_value control_expect)
  if $CONTROL && [ -n "$control" ]; then
    echo "$control"
    return
  fi
  case_value expect
}

# platform_skip_reason: why the case read last does not run on this system, or
# nothing. `platforms` lists the systems a case is for: linux, windows, macos.
platform_skip_reason() {
  local platforms
  platforms=$(case_value platforms)
  [ -n "$platforms" ] || return 0
  case " $platforms " in
    *" $HARNESS_PLATFORM "*) return 0 ;;
  esac
  echo "the case is for $platforms"
}

# The version each of the two apps of an open-twice case is: installed, or
# previous for the one --previous gives.
case_uses_previous() {
  [ "$(case_value first_app)" = previous ] || [ "$(case_value second_app)" = previous ]
}

# previous_skip_reason: why a case that runs the previous version cannot run,
# or nothing.
previous_skip_reason() {
  case_uses_previous || return 0
  [ -n "$PREVIOUS_BIN" ] && return 0
  echo "the case needs an earlier version: give its package with --previous"
}

# --- preparing a run -----------------------------------------------------------

check_machine_free() {
  local running
  running=$(app_pids | tr '\n' ' ')
  [ -z "$running" ] || die "the app is already running (pids $running): another test may be in progress"
  [ -z "$(recover_entries)" ] || die "$CONFIG_DIR/recover is not empty: save it with backup.sh and empty it first"
}

ensure_installed() {
  local deb want
  deb=$(readlink -f "$1")
  [ -f "$deb" ] || die "no package at $1"
  want=$(deb_binary_sha256 "$deb")
  if [ "$want" = "$(installed_sha256)" ]; then
    log "the binary of $(basename "$deb") is already installed"
    return 0
  fi
  log "installing $(basename "$deb")"
  sudo -n apt-get install -y --reinstall --allow-downgrades "$deb" >"$OUT/apt.log" 2>&1 ||
    die "apt-get failed, see $OUT/apt.log"
  [ "$want" = "$(installed_sha256)" ] || die "the installed binary is not the one in $deb"
}

# Without the app every case would wait a minute for it and end launch-failed.
check_app_installed() {
  [ -x "$APP_BIN" ] || die "$APP_BIN is not installed: give a package with --deb"
}

# unpack_previous DEB: unpacks the package of an earlier version under OUT,
# without installing it, and sets PREVIOUS_BIN. Tauri takes the resources of
# a binary in .../data/usr/bin from next to it, not from /usr/lib.
unpack_previous() {
  local deb root=$OUT/previous/data
  deb=$(readlink -f "$1")
  [ -f "$deb" ] || die "no package at $1"
  mkdir -p "$root"
  dpkg-deb -x "$deb" "$root" || die "dpkg-deb could not unpack $deb"
  PREVIOUS_BIN=$root$APP_BIN
  [ -x "$PREVIOUS_BIN" ] || die "$deb has no $APP_BIN"
  log "previous version: $(dpkg-deb -f "$deb" Version), binary sha256 $(sha256_of "$PREVIOUS_BIN")"
}

# --- one case --------------------------------------------------------------------

# Set by each step of a case.
OBSERVED=""
DETAIL=""
# The pid of the app a case started again after killing it.
RESTARTED_PID=""

note() { DETAIL="${DETAIL:+$DETAIL; }$*"; }

# generate SPEC OUT SHA256: runs the generator SPEC names into OUT and, when
# SHA256 is set, checks that OUT has it.
generate() {
  local spec=$1 out=$2 want=$3 gen args
  read -r gen args <<< "$spec"
  [ -f "$HERE/gen/$gen" ] || { note "no generator gen/$gen"; return 1; }
  # shellcheck disable=SC2086 # generator arguments are words
  python3 -I "$HERE/gen/$gen" "$out" $args || { note "generator failed: $spec"; return 1; }
  [ -z "$want" ] && return 0
  [ "$(sha256_of "$out")" = "$want" ] && return 0
  note "$(basename "$out") does not have the sha256 the case gives"
  return 1
}

generate_input() {
  generate "$(case_value generate)" "$1" "$(case_value input_sha256)"
}

# The file a save must write, for the expected-bytes check.
expected_file() { echo "$(dirname "$1")/expected-$(basename "$1")"; }

generate_expected() {
  local spec
  spec=$(case_value expected_generate)
  [ -n "$spec" ] || return 0
  generate "$spec" "$(expected_file "$1")" "$(case_value expected_sha256)"
}

# case_dialog PID: "ID TEXT" of the first dialog of PID whose text has the
# dialog_match of the case, an extended regex; the first dialog when the case
# gives none. A window that is not the dialog the case waits for is passed over.
case_dialog() {
  local pattern id text
  pattern=$(case_value dialog_match)
  while read -r id text; do
    [ -n "$pattern" ] && ! grep -Eq -- "$pattern" <<< "$text" && continue
    echo "$id $text"
    return 0
  done < <(dialogs_of "$1")
  return 1
}

has_case_dialog() { case_dialog "$1" >/dev/null; }

# note_other_dialogs PID: the dialogs of PID, when none is the one of the case.
note_other_dialogs() {
  local others
  others=$(dialogs_of "$1" | cut -d' ' -f2- | paste -sd ';' -)
  [ -n "$others" ] && note "other dialogs: $others"
  return 0
}

observe_rejection() {
  local pid=$1 doc=$2 sha_before=$3 log_file=$4 dialog
  note "log: $(grep -m1 -E '\[OPEN\] (markdown )?failed' "$log_file")"
  if wait_for 10 has_dialog "$pid"; then
    dialog=$(dialogs_of "$pid" | head -1)
    OBSERVED=rejected-with-dialog
    note "dialog: '${dialog#* }'"
  else
    OBSERVED=rejected-without-dialog
  fi
  [ "$(sha256_of "$doc")" = "$sha_before" ] && return 0
  OBSERVED=rejected-but-file-changed
}

# press_case_button PID: presses the button the case names, if it names one.
# Each system's lib.sh says how (press_button).
press_case_button() {
  local label
  label=$(case_value button)
  [ -n "$label" ] || return 0
  press_button "$1" "$label" && return 0
  note "button $label: not pressed"
}

edit_document() {
  local pid=$1 keys_before text keys_after
  keys_before=$(case_value keys_before)
  text=$(case_value type)
  keys_after=$(case_value keys_after)
  focus_document "$pid"
  press_case_button "$pid"
  [ -n "$keys_before" ] && send_keys "$keys_before"
  [ -n "$text" ] && send_text "$text"
  [ -n "$keys_after" ] && send_keys "$keys_after"
  sleep 1
}

file_changed() { [ "$(sha256_of "$1")" != "$2" ]; }

# new_save_lines LOG COUNT: the [SAVE] markdown lines LOG got after its first
# COUNT lines. The Markdown page saves through the backend, which logs both.
new_save_lines() {
  tail -n +"$(( $2 + 1 ))" "$1" | grep -E '\[SAVE\] markdown (success|failed)'
}

markdown_save_logged() { [ -n "$(new_save_lines "$1" "$2")" ]; }

# save_ended DOC SHA LOG COUNT: the file changed, or a .md save was logged.
save_ended() { file_changed "$1" "$2" || markdown_save_logged "$3" "$4"; }

# save_document PID DOC SHA LOG: Ctrl+S, then waits for the file to change or
# for a logged Markdown save. Returns 1, with OBSERVED set, when there are no
# saved bytes to check: save-not-written, save-failed or saved-unchanged.
save_document() {
  local pid=$1 doc=$2 sha_before=$3 log_file=$4 lines_before logged
  lines_before=$(wc -l < "$log_file")
  send_keys_to "$pid" ctrl+s
  if ! wait_for 30 save_ended "$doc" "$sha_before" "$log_file" "$lines_before"; then
    OBSERVED=save-not-written
    return 1
  fi
  logged=$(new_save_lines "$log_file" "$lines_before")
  if grep -q 'markdown failed' <<< "$logged"; then
    OBSERVED=save-failed
    note "log: $(grep -m1 'markdown failed' <<< "$logged")"
    return 1
  fi
  if ! file_changed "$doc" "$sha_before"; then
    OBSERVED=saved-unchanged
    note "log: $(head -1 <<< "$logged")"
    return 1
  fi
  # Let the writer finish: the hash must hold for two seconds.
  local last=""
  while [ "$last" != "$(sha256_of "$doc")" ]; do
    last=$(sha256_of "$doc")
    sleep 2
  done
}

# Bytes of a text file that are not its BOM or line breaks.
text_payload_bytes() {
  local head skip=0
  head=$(head -c 3 "$1" | od -An -tx1 | tr -d ' \n')
  case $head in
    efbbbf*) skip=3 ;;
    fffe*|feff*) skip=2 ;;
  esac
  tail -c +$(( skip + 1 )) "$1" | tr -d '\r\n\000' | wc -c
}

check_same_text() {
  local doc=$1 source=$2
  note "saved $(wc -c < "$doc") bytes, original $(wc -c < "$source") bytes"
  if cmp -s "$doc" "$source"; then
    OBSERVED=opens-whole
  elif [ "$(text_payload_bytes "$doc")" -eq 0 ]; then
    OBSERVED=opens-empty
  else
    OBSERVED=saved-changed
  fi
}

check_expected_bytes() {
  local doc=$1 expected
  expected=$(expected_file "$2")
  note "saved $(wc -c < "$doc") bytes, expected $(wc -c < "$expected") bytes"
  if cmp -s "$doc" "$expected"; then
    OBSERVED=saved-as-expected
    return
  fi
  OBSERVED=saved-changed
  note "first difference: $(cmp "$doc" "$expected" 2>&1 | head -1)"
}

check_zip_match() {
  local doc=$1 match part pattern missing=""
  while IFS= read -r match; do
    part=${match%% *}
    pattern=${match#* }
    unzip -p "$doc" "$part" 2>/dev/null | grep -Eq -- "$pattern" && continue
    missing="${missing:+$missing, }$part: $pattern"
  done < <(case_matches)
  if [ -z "$missing" ]; then
    OBSERVED=saved-as-expected
    return
  fi
  OBSERVED=saved-missing-content
  note "not found: $missing"
}

# --- a second reader of the saved package -------------------------------------------

# python3 with openpyxl, for xlsx-model: the one validators/install.sh leaves,
# else the one on the PATH.
model_python() {
  if [ -x "$HARNESS_VALIDATORS/bin/python" ]; then
    echo "$HARNESS_VALIDATORS/bin/python"
    return
  fi
  echo python3
}

# xlsx-model: every match_N is an extended regex some line of what openpyxl
# reads in the saved file must contain. The lines stay next to it as model.txt.
check_xlsx_model() {
  local doc=$1 model missing
  model=$(dirname "$doc")/model.txt
  if ! has_matches; then
    OBSERVED=model-failed
    note "xlsx-model needs a match_N"
    return
  fi
  if ! "$(model_python)" "$HERE/xlsx_model.py" "$doc" > "$model" 2> "$model.err"; then
    OBSERVED=model-failed
    note "$(head -1 "$model.err")"
    return
  fi
  missing=$(state_missing "$model")
  if [ -z "$missing" ]; then
    OBSERVED=saved-as-expected
    return
  fi
  OBSERVED=saved-missing-content
  note "not found: $missing"
}

# zip-xpath: every match_N is `PART PATH`, an ElementTree path that must find
# an element in that part of the saved file (zip_xpath.py).
check_zip_xpath() {
  local doc=$1 err missing code matches
  err=$(dirname "$doc")/xpath.err
  mapfile -t matches < <(case_matches)
  missing=$(python3 "$HERE/zip_xpath.py" "$doc" "${matches[@]}" 2> "$err")
  code=$?
  case $code in
    0) OBSERVED=saved-as-expected ;;
    1) OBSERVED=saved-missing-content; note "not found: $(paste -sd ';' <<< "$missing")" ;;
    *) OBSERVED=xpath-failed; note "$(head -1 "$err")" ;;
  esac
}

is_package_check() {
  case $(case_value check) in
    zip-match|xlsx-model|zip-xpath) return 0 ;;
  esac
  return 1
}

# The validator validate.py takes for the extension of FILE.
validator_of() {
  case ${1##*.} in
    docx|docm|dotx|xlsx|xlsm|xltx|pptx|pptm|potx) echo ooxml ;;
    odt|ott|ods|ots|odp|otp) echo odf ;;
  esac
}

# The causes of the known findings of a report of validate.py, with counts.
known_causes() {
  awk -F '\t' '$2 == "known" { n[$3]++ } END { for (c in n) { printf "%s%s x%d", sep, c, n[c]; sep = ", " } }' "$1"
}

# The first new findings of a report, as PART: MESSAGE.
new_findings() {
  awk -F '\t' '$2 == "new" { print $5 ": " $8 }' "$1" | head -3 | paste -sd ';'
}

# validate = "ooxml" or "odf": once the check of the case passed, the saved
# file goes through validators/validate.py. A finding the known list does not
# have makes the case saved-invalid. The validators are installed on Linux
# only: elsewhere the case says so and is judged by its check.
validate_saved() {
  local doc=$1 wanted report code causes
  wanted=$(case_value validate)
  [ -n "$wanted" ] || return 0
  [ "$OBSERVED" = saved-as-expected ] || return 0
  if [ "$HARNESS_PLATFORM" != linux ]; then
    note "validate: not run on $HARNESS_PLATFORM"
    return
  fi
  if [ "$(validator_of "$doc")" != "$wanted" ]; then
    OBSERVED=bad-case-file
    note "validate = $wanted for a .${doc##*.}"
    return
  fi
  report=$(dirname "$doc")/validate.txt
  python3 "$HERE/validators/validate.py" "$doc" > "$report" 2> "$report.err"
  code=$?
  case $code in
    0) causes=$(known_causes "$report"); note "validate $wanted: ${causes:-no finding}" ;;
    1) OBSERVED=saved-invalid; note "new findings: $(new_findings "$report")" ;;
    *) OBSERVED=no-validator; note "$(tail -1 "$report.err")" ;;
  esac
}

# check_saved DOC SOURCE: judges the saved DOC by the check of the case, then
# validates it when the case asks for it.
check_saved() {
  local doc=$1 source=$2
  case $(case_value check) in
    same-text) check_same_text "$doc" "$source" ;;
    zip-match) check_zip_match "$doc" ;;
    xlsx-model) check_xlsx_model "$doc" ;;
    zip-xpath) check_zip_xpath "$doc" ;;
    expected-bytes) check_expected_bytes "$doc" "$source" ;;
    *) OBSERVED=saved; note "no check for this case"; return ;;
  esac
  validate_saved "$doc"
}

# --- exporting to PDF ------------------------------------------------------------

# The PDF an open-export-pdf case writes, next to the document it opened.
export_file() { echo "$(dirname "$1")/exported.pdf"; }

has_content() { [ -s "$1" ]; }

# Let the writer finish: the hash must hold for two seconds.
wait_file_settled() {
  local last=""
  while [ "$last" != "$(sha256_of "$1")" ]; do
    last=$(sha256_of "$1")
    sleep 2
  done
}

export_ended() { has_content "$1" || grep -q 'SaveAs failed' "$2"; }

# save_as_pdf PID PDF LOG: Ctrl+Shift+S opens the native Save As dialog, and
# the app takes the format from the extension of the name typed there.
save_as_pdf() {
  local pid=$1 pdf=$2 log_file=$3 dialog
  rm -f "$pdf"
  send_keys_to "$pid" ctrl+shift+s
  if ! wait_for 20 has_case_dialog "$pid"; then
    OBSERVED=export-no-dialog
    note_other_dialogs "$pid"
    return 1
  fi
  dialog=$(case_dialog "$pid")
  note "dialog: '${dialog#* }'"
  type_save_path "${dialog%% *}" "$pdf"
  # The first export of a fresh install builds the font cache before it writes.
  wait_for 120 export_ended "$pdf" "$log_file"
  if ! has_content "$pdf"; then
    OBSERVED=export-not-written
    note "log: $(grep -m1 'SaveAs failed' "$log_file")"
    note "windows: $(windows_report "$pid")"
    return 1
  fi
  wait_file_settled "$pdf"
}

# Every match_N of the case is an extended regex some line of the PDF's text
# must contain. The text stays next to the PDF, for a case that fails.
check_pdf_text() {
  local pdf=$1 text=${1%.pdf}.txt pattern missing=""
  note "exported $(wc -c < "$pdf") bytes"
  if [ "$(head -c 5 "$pdf")" != "%PDF-" ]; then
    OBSERVED=exported-not-pdf
    return
  fi
  if ! command -v pdftotext >/dev/null; then
    OBSERVED=no-pdftotext
    return
  fi
  pdftotext -q -enc UTF-8 "$pdf" "$text"
  while IFS= read -r pattern; do
    grep -Eq -- "$pattern" "$text" && continue
    missing="${missing:+$missing, }$pattern"
  done < <(case_matches)
  if [ -z "$missing" ]; then
    OBSERVED=exported-as-expected
    return
  fi
  OBSERVED=exported-missing-content
  note "not found: $missing"
}

# --- the structure of an exported PDF ----------------------------------------------

# pdf_fonts PDF: a "font=NAME type=T embedded=E subset=S unicode=U" line per
# row of the table of pdffonts, without the tag of a subset in the name.
# Fails when a row does not read.
pdf_fonts() {
  local row
  # A row is read from its right end: a name can hold spaces.
  local kind='(Type [0-9]C?|TrueType)( \(OT\))?'
  # After the name and the type: the encoding, the three flags and the two
  # numbers of the object.
  local rest=' +[^ ]+ +(yes|no) +(yes|no) +(yes|no) +[0-9]+ +[0-9]+ *$'
  local cid_row="^(.*[^ ]) +(CID $kind)$rest" plain_row="^(.*[^ ]) +($kind)$rest"
  while IFS= read -r row; do
    # The longer type first: "CID TrueType" also ends in "TrueType".
    [[ $row =~ $cid_row ]] || [[ $row =~ $plain_row ]] || return 1
    echo "font=${BASH_REMATCH[1]} type=${BASH_REMATCH[2]} embedded=${BASH_REMATCH[5]} subset=${BASH_REMATCH[6]} unicode=${BASH_REMATCH[7]}"
  done < <(pdffonts "$1" 2>/dev/null | tail -n +3) | sed -E 's/^font=[A-Z]{6}\+/font=/'
  [ "${PIPESTATUS[0]}" -eq 0 ]
}

# pdf_glyphs TRACE: glyphs=N, notdef=N and a "notdef.font=NAME N" per font,
# from what `mutool trace` lists. Glyph 0 is the box a font draws for a
# character it does not have: mutool names it .notdef, or 0 without names.
pdf_glyphs() {
  awk '
    /<span / {
      font = $0
      sub(/.*font="/, "", font)
      sub(/".*/, "", font)
      sub(/^[A-Z][A-Z][A-Z][A-Z][A-Z][A-Z]\+/, "", font)
    }
    /<g / {
      glyphs++
      if ($0 ~ /glyph="(\.notdef|0)"/) { notdef++; where[font]++ }
    }
    END {
      print "glyphs=" glyphs + 0
      print "notdef=" notdef + 0
      for (font in where) print "notdef.font=" font " " where[font]
    }
  ' "$1"
}

# The tool the pdf-structure check lacks, or nothing.
pdf_structure_missing_tool() {
  local tool
  for tool in pdftotext pdffonts mutool; do
    command -v "$tool" >/dev/null && continue
    echo "$tool"
    return
  done
}

# pdf_state PDF OUT: writes to OUT what the PDF holds, as lines of text: its
# fonts and two counts of them, its glyph counts and each line of its text as
# "text=LINE". Fails, with a note, when a tool cannot read the PDF.
pdf_state() {
  local pdf=$1 out=$2 text=${1%.pdf}.txt trace=${1%.pdf}.trace
  if ! pdf_fonts "$pdf" > "$out"; then
    note "pdffonts: its table of fonts does not read"
    return 1
  fi
  # grep -c counts the font lines before its own line is added.
  echo "fonts=$(grep -c '^font=' "$out")" >> "$out"
  echo "fonts.not-embedded=$(grep -c '^font=.* embedded=no ' "$out")" >> "$out"
  if ! mutool trace "$pdf" > "$trace" 2>"$trace.err"; then
    note "mutool trace: $(head -1 "$trace.err")"
    return 1
  fi
  pdf_glyphs "$trace" >> "$out"
  rm -f "$trace" "$trace.err"
  pdftotext -q -enc UTF-8 "$pdf" "$text" || { note "pdftotext failed"; return 1; }
  grep -v '^[[:space:]]*$' "$text" | sed 's/^/text=/' >> "$out"
}

# pdf-structure: every match_N of the case is an extended regex a line of the
# state of the PDF must contain (pdf_state). The state stays next to the PDF,
# as exported-state.txt.
check_pdf_structure() {
  local pdf=$1 state=${1%.pdf}-state.txt tool missing
  note "exported $(wc -c < "$pdf") bytes"
  if [ "$(head -c 5 "$pdf")" != "%PDF-" ]; then
    OBSERVED=exported-not-pdf
    return
  fi
  tool=$(pdf_structure_missing_tool)
  if [ -n "$tool" ]; then
    OBSERVED=no-$tool
    return
  fi
  if ! has_matches; then
    OBSERVED=bad-case-file
    note "pdf-structure needs a match_N"
    return
  fi
  if ! pdf_state "$pdf" "$state"; then
    OBSERVED=pdf-check-failed
    return
  fi
  missing=$(state_missing "$state")
  if [ -z "$missing" ]; then
    OBSERVED=exported-as-expected
    return
  fi
  OBSERVED=exported-missing-content
  note "not found: $missing"
}

# Says in the log which pdftotext the pdf-text check uses, or that there is none.
log_pdftotext() {
  local tool version
  if ! tool=$(command -v pdftotext); then
    log "pdftotext: none found; pdf-text cases end in no-pdftotext"
    return
  fi
  # poppler prints its version to standard error.
  version=$(pdftotext -v 2>&1 | head -1)
  log "pdftotext: $tool ($version)"
}

# The same for the two other tools of the pdf-structure check.
# Says in the log which validators the cases with `validate` use.
log_validators() {
  local tool found=""
  for tool in ooxml-validator odfvalidator python; do
    [ -x "$HARNESS_VALIDATORS/bin/$tool" ] && found="$found $tool"
  done
  if [ -z "$found" ]; then
    log "validators: none in $HARNESS_VALIDATORS; cases with validate end in no-validator"
    return
  fi
  log "validators in $HARNESS_VALIDATORS:$found"
}

log_pdf_structure_tools() {
  local tool
  if tool=$(command -v pdffonts); then
    log "pdffonts: $tool ($(pdffonts -v 2>&1 | head -1))"
  else
    log "pdffonts: none found; pdf-structure cases end in no-pdffonts"
  fi
  if tool=$(command -v mutool); then
    log "mutool: $tool ($(mutool -v 2>&1 | head -1))"
  else
    log "mutool: none found; pdf-structure cases end in no-mutool"
  fi
}

export_pdf() {
  local pid=$1 pdf log_file=$3
  pdf=$(export_file "$2")
  save_as_pdf "$pid" "$pdf" "$log_file" || return 0
  case $(case_value check) in
    pdf-text) check_pdf_text "$pdf" ;;
    pdf-structure) check_pdf_structure "$pdf" ;;
    *) OBSERVED=exported; note "no check for this case" ;;
  esac
}

# --- recovery after a kill ---------------------------------------------------------

# The id in "[RECOVER] begin session=ID": the folder of the document under recover/.
recovery_session() {
  sed -n 's/.*\[RECOVER\] begin session=\([0-9]*-[0-9]*\).*/\1/p' "$1" | head -1
}

has_recovery_session() { [ -n "$(recovery_session "$1")" ]; }

# The file the app appends every change of a recovery session to.
recovery_changes() { echo "$CONFIG_DIR/recover/$1/changes/changes0.json"; }

# The number in "[RECOVER] candidates=N": the sessions the start screen got to offer.
recovery_candidates() {
  sed -n 's/.*\[RECOVER\] candidates=\([0-9]*\).*/\1/p' "$1" | head -1
}

has_recovery_candidates() { [ -n "$(recovery_candidates "$1")" ]; }

# Edits the document, waits for the app to record the changes, kills it and
# starts it again with no document. The case does not press Recover.
kill_and_recover() {
  local pid=$1 dir=$2 log_file=$3 session changes offered
  local restart_log=$dir/app-restart.log
  if ! wait_for 10 has_recovery_session "$log_file"; then
    OBSERVED=recovery-not-started
    return
  fi
  session=$(recovery_session "$log_file")
  changes=$(recovery_changes "$session")
  edit_document "$pid"
  if ! wait_for 30 has_content "$changes"; then
    OBSERVED=recovery-not-written
    return
  fi
  wait_file_settled "$changes"
  note "session $session: $(wc -c < "$changes") bytes of changes"
  kill -9 "$pid"
  wait_for 10 process_gone "$pid"
  if ! RESTARTED_PID=$(launch_app "" "$restart_log"); then
    OBSERVED=launch-failed
    RESTARTED_PID=$(app_pids | head -1)
    return
  fi
  OBSERVED=recovery-not-offered
  wait_for 60 has_recovery_candidates "$restart_log" || return 0
  offered=$(recovery_candidates "$restart_log")
  note "log: [RECOVER] candidates=$offered"
  [ "$offered" -ge 1 ] || return 0
  OBSERVED=recovery-offered
  [ -n "$(case_value probe)" ] || return 0
  recover_and_probe "$dir" "$restart_log"
}

# --- the state of the page, asked through the inspector ------------------------------

# probe_expression FILE ARG...: the JavaScript that calls the function of FILE
# with (ARGS, editor, its window, need) and gives its lines as text. need
# throws naming what the page lacks, so a probe fails and does not answer less.
probe_expression() {
  local file=$1 args="" a
  shift
  for a in "$@"; do
    args="${args:+$args, }$(json_str "$a")"
  done
  cat <<'EOF_PROBE_HEAD'
(function () {
  function need(root, path) {
    if (root === null || root === undefined) throw new Error("no editor in the page");
    var names = path.split("."), value = root, i;
    for (i = 0; i < names.length; i++) {
      if (value === null || value === undefined || !(names[i] in Object(value))) {
        throw new Error("no " + names.slice(0, i + 1).join(".") + " in the page: this probe was written for another sdkjs");
      }
      value = value[names[i]];
    }
    return value;
  }
  try {
    var frame = document.querySelector('iframe[name="frameEditor"]');
    var win = frame ? frame.contentWindow : null;
    var editor = win && win.Asc && win.Asc.editor ? win.Asc.editor : null;
    var out = (
EOF_PROBE_HEAD
  cat "$file"
  echo "    )([$args], editor, win, need);"
  cat <<'EOF_PROBE_TAIL'
    return typeof out === "string" ? out : out.join("\n");
  } catch (e) {
    return "PROBE-ERROR " + (e && e.message ? e.message : e);
  }
})()
EOF_PROBE_TAIL
}

# evaluate_js FILE: runs the expression in FILE in the page of the app and
# prints its value. Fails when the inspector does not answer.
evaluate_js() {
  python3 -I "$HERE/evaluate.py" "$HARNESS_INSPECT" "$HARNESS_INSPECT_PORT" "$1"
}

case_has_edit() {
  [ -n "$(case_value keys_before)$(case_value type)$(case_value keys_after)$(case_value button)" ]
}

# A presentation the case types into: on Linux it starts with the inspector,
# which presses the Got it of the tip of a fresh profile (close_feature_tip).
is_presentation_edit() {
  case_has_edit || return 1
  [[ $(case_value input) =~ \.(pptx|ppsx|potx|ppt|pps|odp|otp)$ ]]
}

# The case needs the inspector: it asks the page, or edits a presentation.
wants_inspector() { [ -n "$(case_value probe)" ] || is_presentation_edit; }

# press_in_page SPEC: evaluates a function of probes/ that presses something
# in the page and answers OK, a few times 2 s apart while it throws: the page
# may not show it yet. Fails when it never answered OK.
press_in_page() {
  local file=$OUT/.press.js answer i
  [ -f "$HARNESS_INSPECT" ] || return 1
  write_probe "$1" "$file" || return 1
  for (( i = 0; i < 3; i++ )); do
    answer=$(evaluate_js "$file" 2>/dev/null)
    [[ $answer == OK* ]] && return 0
    sleep 2
  done
  return 1
}

# write_probe SPEC OUT: SPEC is "FILE ARGS", FILE a function in probes/.
write_probe() {
  local name args
  read -r name args <<< "$1"
  [ -f "$HERE/probes/$name" ] || { note "no probe probes/$name"; return 1; }
  # shellcheck disable=SC2086 # probe arguments are words
  probe_expression "$HERE/probes/$name" $args > "$2"
}

# The match_N of the case that no line of the state has.
state_missing() {
  local state=$1 pattern missing=""
  while IFS= read -r pattern; do
    grep -Eq -- "$pattern" "$state" && continue
    missing="${missing:+$missing, }$pattern"
  done < <(case_matches)
  echo "$missing"
}

# A case judged by lines of text with no match_N would be ok whatever they say.
has_matches() { [ -n "$(case_matches)" ]; }

inspector_available() {
  [ -f "$HARNESS_INSPECT" ] && return 0
  OBSERVED=no-inspector
  note "no $HARNESS_INSPECT"
  return 1
}

# The first line of what the last evaluation said went wrong: the error of
# the function, or that of the inspector.
probe_error() {
  local answer=$1 errors=$2 line
  line=$(grep -m1 '^PROBE-ERROR' "$answer" 2>/dev/null)
  [ -n "$line" ] || line=$(head -1 "$errors" 2>/dev/null)
  echo "${line:-no answer}"
}

# Seconds a `do` is tried again: while the inspector names no page, which it
# does a moment after the window is there, and while the function throws
# because what it acts on is not in the page yet.
DO_SECONDS=30
DO_ERROR_SECONDS=10

# run_do KEY DIR: evaluates the function the case names in KEY (`do`,
# `do_after_restart`), which must answer a text that starts with OK. A
# function that throws has not acted, so it can be tried again.
run_do() {
  local key=$1 dir=$2 spec answer="" started=$SECONDS limit=$DO_SECONDS
  spec=$(case_value "$key")
  [ -n "$spec" ] || return 0
  inspector_available || return 1
  write_probe "$spec" "$dir/$key.js" || { OBSERVED=do-failed; return 1; }
  while true; do
    answer=$(evaluate_js "$dir/$key.js" 2>"$dir/probe.err")
    [[ $answer == OK* ]] && break
    echo "$answer" > "$dir/$key.txt"
    [ -n "$answer" ] && limit=$DO_ERROR_SECONDS
    [ $(( SECONDS - started )) -ge "$limit" ] && break
    sleep 1
  done
  if [[ $answer == OK* ]]; then
    note "$key: $answer"
    return 0
  fi
  # The function answered and did not act, or the inspector never ran it.
  OBSERVED=do-failed
  [ -n "$answer" ] || OBSERVED=probe-failed
  note "$key: $(probe_error "$dir/$key.txt" "$dir/probe.err")"
  return 1
}

# probe_page DIR: evaluates the probe of the case until every match_N is in a
# line of what it answers, for probe_seconds at most (30 by default). The
# last answer stays in DIR/state.txt.
probe_page() {
  local dir=$1 state=$1/state.txt seconds missing="" answered=false started=$SECONDS
  inspector_available || return 0
  if ! has_matches; then
    OBSERVED=bad-case-file
    note "a probe needs a match_N"
    return
  fi
  write_probe "$(case_value probe)" "$dir/probe.js" || { OBSERVED=probe-failed; return; }
  seconds=$(case_value probe_seconds)
  while true; do
    if evaluate_js "$dir/probe.js" > "$state.new" 2>"$dir/probe.err" && ! grep -q '^PROBE-ERROR' "$state.new"; then
      answered=true
      mv "$state.new" "$state"
      missing=$(state_missing "$state")
      [ -z "$missing" ] && break
    fi
    [ $(( SECONDS - started )) -ge "${seconds:-30}" ] && break
    sleep 1
  done
  if ! $answered; then
    OBSERVED=probe-failed
    note "probe: $(probe_error "$state.new" "$dir/probe.err")"
    return
  fi
  note "state: $(wc -l < "$state") lines"
  if [ -z "$missing" ]; then
    OBSERVED=state-as-expected
    return
  fi
  OBSERVED=state-mismatch
  note "not found: $missing"
}

# open-probe on a document that opened: the keys of the case, its `do`, then
# the probe.
probe_document() {
  local pid=$1 dir=$2
  case_has_edit && edit_document "$pid"
  run_do "do" "$dir" || return 0
  probe_page "$dir"
}

# refused-probe: the open was refused with its dialog and the file is as it
# was. With the dialog closed, the probe says what the page shows.
probe_after_rejection() {
  local pid=$1 dir=$2
  [ "$(case_value action)" = refused-probe ] || return 0
  [ "$OBSERVED" = rejected-with-dialog ] || return 0
  dismiss_dialogs "$pid"
  probe_page "$dir"
}

# edit-kill-recover with a probe: `do_after_restart` presses Recover on the
# start screen, the document opens in its editor and the probe asks for it.
recover_and_probe() {
  local dir=$1 restart_log=$2
  run_do do_after_restart "$dir" || return 0
  if [ "$(wait_open "$restart_log" 120)" != ready ]; then
    OBSERVED=recovery-not-opened
    note "log: $(grep -m1 -E '\[RECOVER\] load|\[OPEN\] failed' "$restart_log" || echo 'no [RECOVER] load line')"
    return
  fi
  # The recorded changes are applied after the editor says it is ready.
  sleep 3
  probe_page "$dir"
}

# --- the same file in a second window ------------------------------------------------

# What the backend logs when it refuses a file another window has open.
ELSEWHERE_LINE='\[OPEN\] the file is open in another window'

# The pid of the second app of an open-twice case, for run_case to end.
SECOND_PID=""

# second_state LOG: refused once the log of the second app says the file is
# open in another window; else what open_state says.
second_state() {
  grep -q "$ELSEWHERE_LINE" "$1" && { echo refused; return 0; }
  open_state "$1"
}

# wait_second LOG SECONDS: prints refused, failed, ready or timeout.
wait_second() {
  local i
  for (( i = 0; i < $2 * 2; i++ )); do
    second_state "$1" && return 0
    sleep 0.5
  done
  echo timeout
}

# app_binary WHICH: the binary of the installed app, or of the previous version.
app_binary() {
  [ "$1" = previous ] && { echo "$PREVIOUS_BIN"; return; }
  echo "$APP_BIN"
}

# first_app_log DIR: the log of the app a case starts with. The one of an
# earlier version has a name of its own: the open times of DIR/app.log are
# those of the installed app (scripts/check-budget.mjs).
first_app_log() {
  [ "$(case_value first_app)" = previous ] && { echo "$1/app-previous.log"; return; }
  echo "$1/app.log"
}

# launch_first FILE LOG: the app a case starts with: the installed one unless
# the case says first_app = "previous".
launch_first() {
  [ "$(case_value first_app)" = previous ] || { launch_app "$1" "$2"; return; }
  launch_with "$PREVIOUS_BIN" "$1" "$2"
}

# launch_second FILE LOG: the second app of an open-twice case.
launch_second() {
  [ "$(case_value second_app)" = previous ] || { launch_second_app "$1" "$2"; return; }
  launch_with "$PREVIOUS_BIN" "$1" "$2"
}

# observe_second PID LOG: sets OBSERVED from what the second app did with a
# file the first has open. Refused as it must be: the log line and a dialog.
observe_second() {
  local second=$1 log_file=$2 state dialog
  state=$(wait_second "$log_file" 120)
  if [ "$state" = failed ]; then
    OBSERVED=second-open-failed
    note "second: $(grep -m1 -E '\[OPEN\] (markdown )?failed' "$log_file")"
    return
  fi
  if [ "$state" != refused ]; then
    # ready: the second app opened the file too; or timeout.
    OBSERVED=second-opens
    [ "$state" = timeout ] && OBSERVED=second-open-timeout
    return
  fi
  note "second: $(grep -m1 "$ELSEWHERE_LINE" "$log_file")"
  if ! wait_for 20 has_case_dialog "$second"; then
    OBSERVED=second-refused-without-dialog
    note "windows of the second app: $(windows_report "$second")"
    return
  fi
  dialog=$(case_dialog "$second")
  note "dialog: '${dialog#* }'"
  OBSERVED=second-refused-open-elsewhere
}

# first_keeps_document PID DOC SHA LOG: the first app is still there with its
# window and the file is as it was. With a `check`, the case then types into
# the first and saves, and the check must find the saved file as the case says.
# Sets OBSERVED only when the first app does not hold.
first_keeps_document() {
  local pid=$1 doc=$2 sha_before=$3 log_file=$4 refused=$OBSERVED
  if process_gone "$pid" || ! has_main_window "$pid"; then
    OBSERVED=first-closed
    return
  fi
  if [ "$(sha256_of "$doc")" != "$sha_before" ]; then
    OBSERVED=first-file-changed
    return
  fi
  is_package_check || return 0
  edit_document "$pid"
  if ! save_document "$pid" "$doc" "$sha_before" "$log_file"; then
    OBSERVED=first-$OBSERVED
    return
  fi
  check_saved "$doc" ""
  if [ "$OBSERVED" != saved-as-expected ]; then
    OBSERVED=first-$OBSERVED
    return
  fi
  note "first: saved-as-expected"
  OBSERVED=$refused
}

# open-twice: with the document open in one app, a second one is started on
# the same file. The second must refuse it; it is ended before the first is
# asked to go on, so no key goes to the wrong window.
open_twice() {
  local pid=$1 doc=$2 sha_before=$3 log_file=$4
  local second_log
  second_log=$(dirname "$doc")/app-second.log
  if ! SECOND_PID=$(launch_second "$doc" "$second_log"); then
    OBSERVED=second-launch-failed
    SECOND_PID=""
    return
  fi
  observe_second "$SECOND_PID" "$second_log"
  [ "$OBSERVED" = second-refused-open-elsewhere ] || return 0
  end_process "$SECOND_PID"
  SECOND_PID=""
  first_keeps_document "$pid" "$doc" "$sha_before" "$log_file"
}

# --- Open from the start screen --------------------------------------------------------

# The start screen is up once it has asked for the documents to recover.
start_screen_ready() { has_recovery_candidates "$1"; }

# press_until_dialog PID KEYS: gives the start screen the focus and presses
# KEYS, up to three times, until the app shows the dialog of the case. A page
# that has just loaded may not have the focus of the window yet.
press_until_dialog() {
  local pid=$1 keys=$2 try
  for try in 1 2 3; do
    focus_start_screen "$pid"
    send_keys "$keys"
    wait_for 7 has_case_dialog "$pid" && return 0
  done
  return 1
}

# open_with_dialog PID DOC LOG: on the start screen, the keys of the case
# (Ctrl+O) open the native Open dialog, and the path of DOC is typed there.
# Returns 1, with OBSERVED set, when there is no start screen or no dialog.
open_with_dialog() {
  local pid=$1 doc=$2 log_file=$3 dialog
  if ! wait_for 60 start_screen_ready "$log_file"; then
    OBSERVED=no-start-screen
    return 1
  fi
  if ! press_until_dialog "$pid" "$(case_value keys_before)"; then
    OBSERVED=open-no-dialog
    note "windows: $(windows_report "$pid")"
    return 1
  fi
  dialog=$(case_dialog "$pid")
  note "dialog: '${dialog#* }'"
  type_open_path "${dialog%% *}" "$doc"
}

observe_open_document() {
  local pid=$1 doc=$2 source=$3 sha_before=$4 log_file=$5 action
  action=$(case_value action)
  note "log: $(grep -m1 -E '\[OPEN\] (markdown )?success' "$log_file")"
  # The editor keeps loading for a moment after it says it is ready.
  sleep 3
  if [ "$action" = open ] || [ "$action" = start-open-dialog ]; then
    OBSERVED=opens
    return
  fi
  if [ "$action" = open-twice ]; then
    open_twice "$pid" "$doc" "$sha_before" "$log_file"
    return
  fi
  if [ "$action" = open-export-pdf ]; then
    export_pdf "$pid" "$doc" "$log_file"
    return
  fi
  if [ "$action" = open-probe ]; then
    probe_document "$pid" "$(dirname "$doc")"
    return
  fi
  if [ "$action" = refused-probe ]; then
    OBSERVED=opens
    return
  fi
  if [ "$action" = edit-kill-recover ]; then
    kill_and_recover "$pid" "$(dirname "$doc")" "$log_file"
    return
  fi
  [ "$action" = open-edit-save ] && edit_document "$pid"
  save_document "$pid" "$doc" "$sha_before" "$log_file" || return
  check_saved "$doc" "$source"
}

# Seconds the window of the case gets to close by itself. A case with a probe
# saves nothing, and a document its probe selected in or its `do` changed asks
# before it closes: a longer wait would not close it.
close_wait() {
  [ -n "$(case_value probe)" ] && { echo 5; return; }
  echo 20
}

wants_screenshot() {
  [ "$1" = true ] || return 0
  $ALWAYS_SHOOT && return 0
  [ "$(case_value screenshot)" = always ]
}

# Leaves the user's recovery folder as the run found it: empty.
clear_new_recovery() {
  local entries entry
  entries=$(recover_entries | tr '\n' ' ')
  [ -z "$entries" ] && return 0
  note "the case left recovery data, removed: $entries"
  # One by one: the macOS config folder has a space in its path.
  while IFS= read -r entry; do
    rm -rf -- "$entry"
  done < <(recover_entries)
}

# note_app_abort LOG: the assertion that stopped the app or its web process,
# when its log has one. WebKitGTK writes it there before it aborts.
note_app_abort() {
  local line
  line=$(grep -m1 -o "Assertion '.*' failed" "$1" 2>/dev/null)
  [ -n "$line" ] && note "app log: $line"
  return 0
}

RESULTS=()

record_case() {
  local name=$1 ok=$2 expected=$3 shot=$4 seconds=$5 shot_json=null
  [ -n "$shot" ] && shot_json=$(json_str "$shot")
  RESULTS+=("{\"case\": $(json_str "$name"), \"ok\": $ok, \"expected\": $(json_str "$expected"), \"observed\": $(json_str "$OBSERVED"), \"detail\": $(json_str "$DETAIL"), \"screenshot\": $shot_json, \"seconds\": $seconds}")
  log "$name: ok=$ok observed=$OBSERVED"
}

# A skipped case is ok: it says nothing about the build.
record_skipped() {
  local name=$1 reason=$2
  RESULTS+=("{\"case\": $(json_str "$name"), \"ok\": true, \"expected\": $(json_str "$(expected_outcome)"), \"observed\": \"skipped\", \"detail\": $(json_str "skipped on $PLATFORM_LABEL: $reason"), \"screenshot\": null, \"seconds\": 0, \"skipped\": true}")
  log "$name: skipped: $reason"
}

run_case() {
  local name=$1 started=$SECONDS expected dir source doc sha_before pid state ok shot="" reason
  local launch_file app_log
  OBSERVED=""
  DETAIL=""
  RESTARTED_PID=""
  SECOND_PID=""
  if ! read_case "$HERE/cases/$name.toml"; then
    OBSERVED=bad-case-file
    record_case "$name" false "" "" 0
    return
  fi
  reason=$(platform_skip_reason)
  [ -n "$reason" ] || reason=$(previous_skip_reason)
  if [ -n "$reason" ]; then
    record_skipped "$name" "$reason"
    return
  fi
  expected=$(expected_outcome)
  dir=$OUT/$name
  source=$dir/source/$(case_value input)
  doc=$dir/$(case_value input)
  mkdir -p "$dir/source"
  if ! generate_input "$source" || ! generate_expected "$source"; then
    OBSERVED=no-input
    record_case "$name" false "$expected" "" $(( SECONDS - started ))
    return
  fi
  cp "$source" "$doc"
  sha_before=$(sha256_of "$doc")
  # Only a case that needs it starts the app with its inspector open.
  LAUNCH_ENV=()
  wants_inspector && mapfile -t LAUNCH_ENV < <(inspector_env)
  # A start-open-dialog case starts with no document and opens it from there.
  launch_file=$doc
  [ "$(case_value action)" = start-open-dialog ] && launch_file=""
  app_log=$(first_app_log "$dir")
  if ! pid=$(launch_first "$launch_file" "$app_log"); then
    OBSERVED=launch-failed
    pid=$(app_pids | head -1)
  elif [ -n "$launch_file" ] || open_with_dialog "$pid" "$doc" "$app_log"; then
    state=$(wait_open "$app_log" 120)
    case $state in
      failed)
        observe_rejection "$pid" "$doc" "$sha_before" "$app_log"
        probe_after_rejection "$pid" "$dir"
        ;;
      ready) observe_open_document "$pid" "$doc" "$source" "$sha_before" "$app_log" ;;
      *) OBSERVED=open-timeout ;;
    esac
  fi
  # A case that started the app again leaves that one to close.
  [ -n "$RESTARTED_PID" ] && pid=$RESTARTED_PID
  ok=false
  [ "$OBSERVED" = "$expected" ] && ok=true
  [ "$ok" = true ] || note_app_abort "$app_log"
  if wants_screenshot "$ok"; then
    shot=$name/screen.png
    screenshot "$OUT/$shot" || shot=""
  fi
  # A second app that is still there: it opened the file, or showed no dialog.
  [ -n "$SECOND_PID" ] && end_process "$SECOND_PID"
  if [ -n "$pid" ]; then
    dismiss_dialogs "$pid"
    local closed
    closed=$(close_app "$pid" "$(close_wait)")
    [ "$closed" = closed ] || note "app close: $closed"
  fi
  clear_new_recovery
  record_case "$name" "$ok" "$expected" "$shot" $(( SECONDS - started ))
}

# --- result ---------------------------------------------------------------------

write_result() {
  local file=$OUT/result.json i mode=normal
  $CONTROL && mode=control
  {
    echo "{"
    echo "  \"date\": $(json_str "$(iso_now)"),"
    echo "  \"mode\": $(json_str "$mode"),"
    echo "  \"package\": $(json_str "$(installed_version)"),"
    echo "  \"binary_sha256\": $(json_str "$(installed_sha256)"),"
    echo "  \"cases\": ["
    for (( i = 0; i < ${#RESULTS[@]}; i++ )); do
      local comma=,
      [ $(( i + 1 )) -eq ${#RESULTS[@]} ] && comma=""
      echo "    ${RESULTS[$i]}$comma"
    done
    echo "  ]"
    echo "}"
  } > "$file"
  echo "$file"
}

all_ok() {
  local r
  for r in "${RESULTS[@]}"; do
    [[ $r == *'"ok": false'* ]] && return 1
  done
  return 0
}

main() {
  parse_args "$@"
  mkdir -p "$OUT" || die "cannot create $OUT"
  check_machine_free
  [ -n "$DEB" ] && ensure_installed "$DEB"
  check_app_installed
  [ -n "$PREVIOUS_DEB" ] && unpack_previous "$PREVIOUS_DEB"
  log_pdftotext
  log_pdf_structure_tools
  log_validators
  $KEEP_DISPLAY || trap stop_display EXIT
  start_display
  local name
  for name in $(selected_cases); do
    run_case "$name"
  done
  write_result
  all_ok || exit 1
}

# mac/run.sh sources this file for its case logic and runs its own main.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
