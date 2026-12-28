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

# Official jobs bind the selected package to the installed binary before any launch.
check_release() {
  [ "${HARNESS_MODE:-}" = release ] || return 0
  python3 "$HERE/release_identity.py" "$HARNESS_PLATFORM" "$@" ||
    die "release identity check failed"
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
  check_release previous "$deb"
  mkdir -p "$root"
  dpkg-deb -x "$deb" "$root" || die "dpkg-deb could not unpack $deb"
  PREVIOUS_BIN=$root$APP_BIN
  if [ "${HARNESS_MODE:-}" = release ]; then
    check_release previous "$deb" "$(dpkg-deb -f "$deb" Version)" "$PREVIOUS_BIN" "$(deb_binary_sha256 "$deb")"
  fi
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

# Keep an inspector timeout separate from a missing or unexpected edit.
pptx_probe() {
  probe_expression "$HERE/probes/pptx-save.js" "$1" "$(case_value type)" |
    python3 -I "$HERE/evaluate.py" --bounded "$HARNESS_INSPECT" "$HARNESS_INSPECT_PORT" /dev/stdin
}

pptx_state() {
  local value status=0
  value=$(pptx_probe "$1" 2>/dev/null) || status=$?
  if [ "$status" = 124 ]; then
    echo timeout
  elif [ "$status" = 0 ] && [[ $value =~ ^(complete|partial|unchanged|other)\ (focused|blurred)\ (armed|seen|missing)$ ]]; then
    echo "$value"
  else
    echo unavailable
  fi
}

pptx_focused() {
  local pid=$1 window=$2
  [[ $window =~ ^[1-9][0-9]*$ ]] &&
    [ "$(x xdotool getwindowpid "$window")" = "$pid" ] &&
    [ "$(x xdotool getactivewindow)" = "$window" ]
}

# Only the Linux text-box fixture. Never retry a key or save a partial edit.
pptx_edit_save() {
  local pid=$1 doc=$2 source=$3 before=$4 app_log=$5 state started=no status=0 window
  OBSERVED=edit-focus-lost
  window=$(main_window "$pid") || return 1
  [[ $window =~ ^[1-9][0-9]*$ ]] || return 1
  focus_document "$pid" "$window" && pptx_focused "$pid" "$window" || return 1
  OBSERVED=edit-key-failed
  send_keys "$(case_value keys_before)" && send_text "$(case_value type)" || return 1
  sleep 1
  state=$(pptx_state before)
  note "before=$state"
  case $state in
    timeout) OBSERVED=edit-probe-timeout ;;
    unavailable|*" missing") OBSERVED=edit-probe-unavailable ;;
    *" blurred "*) OBSERVED=edit-focus-lost ;;
    "complete focused armed") OBSERVED="" ;;
    *) OBSERVED=edit-incomplete ;;
  esac
  [ -z "$OBSERVED" ] || return 1
  save_document "$pid" "$doc" "$before" "$app_log" strict "$window" || status=$?
  grep -Fq '[SAVE] docType=slide ' "$app_log" && started=yes
  note "after=$(pptx_state after) save-log=$started"
  if file_changed "$doc" "$before"; then
    note "hash=changed"
  else
    note "hash=unchanged"
  fi
  [ "$status" = 0 ] || return 1
  check_saved "$doc" "$source"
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

# save_document PID DOC SHA LOG [strict [WINDOW]]: Ctrl+S, then waits for the file to change or
# for a logged Markdown save. Returns 1, with OBSERVED set, when there are no
# saved bytes to check: save-not-written, save-failed or saved-unchanged.
# In strict mode a failed key dispatch stops the check with save-key-failed.
save_document() {
  local pid=$1 doc=$2 sha_before=$3 log_file=$4 lines_before logged
  lines_before=$(wc -l < "$log_file")
  if [ "$#" -ge 6 ]; then
    # Never switch windows between verifying the live edit and sending Save.
    if ! pptx_focused "$pid" "$6"; then
      OBSERVED=save-focus-lost
      return 1
    fi
    local key_status=0
    x timeout -k 1 3 python3 -I "$HERE/pptx_save_key.py" "$pid" "$6" || key_status=$?
    if [ "$key_status" = 3 ]; then
      OBSERVED=save-focus-lost
      return 1
    elif [ "$key_status" != 0 ]; then
      OBSERVED=save-key-failed
      return 1
    fi
  elif ! send_keys_to "$pid" ctrl+s && [ "${5:-}" = strict ]; then
    OBSERVED=save-key-failed
    return 1
  fi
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

# export_ended FILE LOG PID: written, failed, or, in an open-save-as case, a
# dialog came up instead.
export_ended() { has_content "$1" || grep -q 'SaveAs failed' "$2" || has_save_as_question "$3"; }

# save_as_named PID FILE LOG: Ctrl+Shift+S opens the native Save As dialog,
# which gets FILE: typed into it, or answered by the fake portal. The app
# takes the format from the extension of the name. Returns 1, with OBSERVED
# set, when nothing was written.
save_as_named() {
  local pid=$1 file=$2 log_file=$3
  rm -f "$file"
  if ! ask_until_dialog "$pid" 1 20; then
    dialog_missing export-no-dialog "$pid"
    return 1
  fi
  fill_dialog "$pid" "$(typed_save_path "$file")" type_save_path "$log_file" || return 1
  # The first export of a fresh install builds the font cache before it writes.
  wait_for 120 export_ended "$file" "$log_file" "$pid"
  if has_save_as_question "$pid"; then
    OBSERVED=save-as-asked
    note "dialog: '$(first_dialog_title "$pid")'"
    return 1
  fi
  if ! has_content "$file"; then
    OBSERVED=export-not-written
    note "log: $(grep -m1 'SaveAs failed' "$log_file")"
    note "windows: $(windows_report "$pid")"
    return 1
  fi
  wait_file_settled "$file"
}

first_dialog_title() { dialogs_of "$1" | head -1 | cut -d' ' -f2-; }

# has_save_as_question PID: an open-save-as case where the app shows a dialog
# instead of writing. The PDF export is not asked about it: the first one of
# a fresh install can show the notice that the fonts are being prepared.
has_save_as_question() {
  [ "$(case_value action)" = open-save-as ] || return 1
  has_dialog "$1"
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

# Says in the log what the cases with the fake portal run on: the GTK the app
# links, the python3-gi of the portal and the dbus-daemon of its bus.
log_portal_tools() {
  local package version
  for package in libgtk-3-0 libgtk-3-0t64 python3-gi dbus-daemon dbus; do
    version=$(dpkg-query -W -f='${Version}' "$package" 2>/dev/null) || continue
    [ -n "$version" ] && log "portal: $package $version"
  done
  command -v dbus-daemon >/dev/null || log "portal: no dbus-daemon; the portal-mock cases end in portal-not-started"
}

export_pdf() {
  local pid=$1 pdf log_file=$3
  pdf=$(export_file "$2")
  save_as_named "$pid" "$pdf" "$log_file" || return 0
  case $(case_value check) in
    pdf-text) check_pdf_text "$pdf" ;;
    pdf-structure) check_pdf_structure "$pdf" ;;
    *) OBSERVED=exported; note "no check for this case" ;;
  esac
}

# --- Save As to another format -------------------------------------------------------

# The file an open-save-as case writes: its save_as, next to the document.
save_as_file() { echo "$(dirname "$1")/$(case_value save_as)"; }

# typed_save_path FILE: what goes into the dialog for FILE: save_as_typed of
# the case, in the same folder, when the case types another name than the
# file it expects (a name with no extension, which the app completes).
typed_save_path() {
  local typed
  typed=$(case_value save_as_typed)
  [ -n "$typed" ] || { echo "$1"; return; }
  echo "$(dirname "$1")/$typed"
}

# open-save-as: Save As with the name of the case, whose extension picks the
# format. The saved file is judged by the check of the case.
save_as_document() {
  local pid=$1 file log_file=$3
  file=$(save_as_file "$2")
  save_as_named "$pid" "$file" "$log_file" || return 0
  case $(case_value check) in
    zip-match) check_zip_match "$file" ;;
    *) OBSERVED=saved; note "no check for this case" ;;
  esac
  validate_saved "$file"
  check_title "$pid"
  check_log "$log_file"
}

# title_match: once the saved file is as expected, the title of the window
# must match this extended regex: the window edits the file it saved.
check_title() {
  local pattern title
  pattern=$(case_value title_match)
  [ -n "$pattern" ] || return 0
  [ "$OBSERVED" = saved-as-expected ] || return 0
  wait_for 10 title_matches "$1" "$pattern" && return 0
  title=$(main_window_title "$1")
  OBSERVED=title-not-of-saved-file
  note "title: '$title'"
}

title_matches() { main_window_title "$1" | grep -Eq -- "$2"; }

# log_match: once the saved file is as expected, the app log must have a line
# that matches this extended regex, such as the filters the dialog was given.
check_log() {
  local pattern
  pattern=$(case_value log_match)
  [ -n "$pattern" ] || return 0
  [ "$OBSERVED" = saved-as-expected ] || return 0
  grep -Eq -- "$pattern" "$1" && return 0
  OBSERVED=log-mismatch
  note "no line of the app log matches: $pattern"
}

# open-export-save: File > Export, pressed by the `do` of the case, writes the
# copy named save_as, judged by the check of the case. The window stays on its
# document: the edit and the Ctrl+S that follow rewrite the document, which
# keeps kept_part (it is still of its own format) and gets kept_match ("PART
# REGEX"), and leave the copy as it was.
export_and_save() {
  local pid=$1 doc=$2 sha_before=$3 log_file=$4 copy sha_copy kept
  copy=$(save_as_file "$doc")
  save_as_named "$pid" "$copy" "$log_file" || return 0
  check_saved "$copy" ""
  [ "$OBSERVED" = saved-as-expected ] || return 0
  sha_copy=$(sha256_of "$copy")
  edit_document "$pid"
  save_document "$pid" "$doc" "$sha_before" "$log_file" || return 0
  if file_changed "$copy" "$sha_copy"; then
    OBSERVED=copy-written-again
    return
  fi
  if ! unzip -l "$doc" 2>/dev/null | grep -q " $(case_value kept_part)\$"; then
    OBSERVED=document-format-changed
    note "no $(case_value kept_part) in $(basename "$doc")"
    return
  fi
  kept=$(case_value kept_match)
  if ! unzip -p "$doc" "${kept%% *}" 2>/dev/null | grep -Eq -- "${kept#* }"; then
    OBSERVED=document-not-saved-here
    note "not found in $(basename "$doc"): $kept"
    return
  fi
  OBSERVED=exported-then-saved
}

# new-save: the app starts on a blank document of new_document (word, cell or
# slide), the case types into it and Ctrl+S saves it as save_as_typed, a name
# with no extension: the app gives it the one of the format it offers, and
# the case expects save_as.
save_new_document() {
  local pid=$1 dir=$2 log_file=$3 file
  file=$dir/$(case_value save_as)
  # The editor keeps loading for a moment after it says it is ready.
  sleep 3
  case_has_edit && edit_document "$pid"
  save_as_named "$pid" "$file" "$log_file" || return 0
  check_saved "$file" ""
  check_log "$log_file"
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
wants_inspector() { [ -n "$(case_value probe)$(case_value do)" ] || is_presentation_edit; }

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

layout_owns_pid() {
  [ -n "$1" ] && [ -n "$2" ] && [ "$APP_BIN" -ef "/proc/$1/exe" ] &&
    grep -zFxq -- "HOME=$2" "/proc/$1/environ" 2>/dev/null
}

# Limit discovery to this case during both launches. A failed launch may
# still have started a process without a window. Return only its own pid.
launch_layout() (
  local home=$3 candidate
  app_pids() {
    local p
    for p in $(pgrep -x "$APP_PROC"); do
      if layout_owns_pid "$p" "$home"; then echo "$p"; fi
    done
  }
  if candidate=$(launch_app "$1" "$2") && layout_owns_pid "$candidate" "$home"; then
    echo "$candidate"
    return 0
  fi
  app_pids | head -1
  return 1
)

# Only the disposable Linux layout profile is allowed to persist units.
probe_layout_on_reopen() {
  local first_pid=$1 doc=$2 before=$3 dir log_file window closed
  dir=$(dirname "$doc")
  log_file=$dir/reopen.log
  OBSERVED=layout-focus-lost
  window=$(main_window "$first_pid") || return 0
  [ -n "$window" ] && [ "$(x xdotool getactivewindow)" = "$window" ] || return 0
  run_do do "$dir" || return 0
  OBSERVED=layout-close-failed
  layout_owns_pid "$first_pid" "$profile" || return 0
  closed=$(close_app "$first_pid")
  # Do not close the original pid again if the second launch fails.
  layout_first_closed=true
  [ "$closed" = closed ] || return 0
  OBSERVED=layout-file-changed
  file_changed "$doc" "$before" && return 0
  OBSERVED=layout-reopen-failed
  RESTARTED_PID=$(launch_layout "$doc" "$log_file" "$profile") || return 0
  [ "$(wait_open "$log_file" 120)" = ready ] || return 0
  sleep 3
  OBSERVED=layout-focus-lost
  window=$(main_window "$RESTARTED_PID") || return 0
  [ -n "$window" ] && [ "$(x xdotool getactivewindow)" = "$window" ] || return 0
  run_do do_after_restart "$dir" || return 0
  probe_page "$dir"
  [ "$OBSERVED" != probe-failed ] || OBSERVED=layout-controls-unavailable
  if [ "$(x xdotool getactivewindow)" != "$window" ]; then
    OBSERVED=layout-focus-lost
  elif file_changed "$doc" "$before"; then
    OBSERVED=layout-file-changed
  fi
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

# open_with_dialog PID DOC LOG: on the start screen, the keys of the case
# (Ctrl+O) open the native Open dialog, and DOC goes into it. The click and
# the keys are tried three times, 7 s apart: a page that has just loaded may
# not have the focus of the window yet. Returns 1, with OBSERVED set, when
# there is no start screen, no dialog, or the portal gave no file.
open_with_dialog() {
  local pid=$1 doc=$2 log_file=$3
  if ! wait_for 60 start_screen_ready "$log_file"; then
    OBSERVED=no-start-screen
    return 1
  fi
  if ! ask_until_dialog "$pid" 3 7; then
    dialog_missing open-no-dialog "$pid"
    note "windows: $(windows_report "$pid")"
    return 1
  fi
  fill_dialog "$pid" "$doc" type_open_path "$log_file"
}

# --- native dialogs: typed into, or answered by the fake portal --------------------

# ask_dialog PID: the keys that open the dialog of the action.
ask_dialog() {
  case $(case_value action) in
    start-open-dialog)
      focus_start_screen "$1"
      send_keys "$(case_value keys_before)"
      ;;
    open-print|open-print-twice) send_keys_to "$1" ctrl+p ;;
    # A document with no file: Ctrl+S goes straight to the dialog.
    new-save) send_keys_to "$1" ctrl+s ;;
    # File > Export, pressed in the page by the `do` of the case.
    open-export-save) press_in_page "$(case_value do)" ;;
    *) ask_save_dialog "$1" ;;
  esac
}

# ask_save_dialog PID: Ctrl+Shift+S opens the panel of formats of Save As on
# the format the document is saved in; Return picks it and the dialog opens.
# The keys of the case pick another format first (save_format_keys).
ask_save_dialog() {
  send_keys_to "$1" ctrl+shift+s
  sleep 1
  send_keys_to "$1" "$(case_value save_format_keys) Return"
}

# dialog_up PID CALLS: the dialog of the action is there: a window of the
# app or, with the fake portal, a call to its method more than CALLS.
dialog_up() {
  case_uses_portal || { has_case_dialog "$1"; return; }
  portal_called_more "$(dialog_method)" "$2"
}

# ask_until_dialog PID TRIES SECONDS: the keys of the action, up to TRIES
# times, until its dialog is there; SECONDS each time.
ask_until_dialog() {
  local pid=$1 tries=$2 seconds=$3 calls=0 try
  case_uses_portal && calls=$(portal_calls "$(dialog_method)")
  for (( try = 0; try < tries; try++ )); do
    ask_dialog "$pid"
    wait_for "$seconds" dialog_up "$pid" "$calls" && return 0
  done
  return 1
}

# dialog_missing OUTCOME PID: the dialog did not come. With the fake portal,
# a window of the app instead is the dialog of GTK: the portal was not used.
dialog_missing() {
  OBSERVED=$1
  case_uses_portal || { note_other_dialogs "$2"; return 0; }
  has_dialog "$2" || return 0
  OBSERVED=portal-not-used
  note "dialog of GTK: '$(first_dialog_title "$2")'"
}

# fill_dialog PID FILE TYPER LOG: FILE goes into the dialog that is up: TYPER
# (type_save_path, type_open_path) types it, or the fake portal, which was
# started with it, answers. Returns 1, with OBSERVED set, when the portal
# answers with no file.
fill_dialog() {
  local pid=$1 file=$2 typer=$3 log_file=$4 dialog
  if ! case_uses_portal; then
    dialog=$(case_dialog "$pid")
    note "dialog: '${dialog#* }'"
    "$typer" "${dialog%% *}" "$file"
    return 0
  fi
  note "portal: $(portal_last "$(dialog_method)")"
  [ "$(portal_response)" = file ] && return 0
  kept_without_file "$pid" "$file" "$log_file"
  return 1
}

# --- the fake desktop portal (Linux) ------------------------------------------------

case_uses_portal() { [ "$(case_value dialog)" = portal-mock ]; }

# portal_response: what the file chooser of the fake portal answers: file,
# empty (success with no file) or cancel. A cancel also cancels the print dialog.
portal_response() {
  local response
  response=$(case_value portal_response)
  echo "${response:-file}"
}

portal_delay_ms() {
  local delay
  delay=$(case_value portal_delay_ms)
  echo "${delay:-0}"
}

# portal_case_error: what is wrong with the portal keys of the case, or nothing.
portal_case_error() {
  local dialog
  dialog=$(case_value dialog)
  [ -z "$dialog" ] && return 0
  [ "$dialog" = portal-mock ] || { echo "dialog = $dialog: only portal-mock is known"; return; }
  [[ $(portal_response) =~ ^(file|empty|cancel)$ ]] || { echo "portal_response = $(portal_response)"; return; }
  [[ $(portal_delay_ms) =~ ^[0-9]+$ ]] || echo "portal_delay_ms = $(portal_delay_ms)"
}

# dialog_method: the method of the portal the dialog of the action calls.
dialog_method() {
  case $(case_value action) in
    start-open-dialog|start-probe) echo FileChooser.OpenFile ;;
    open-print|open-print-twice) echo Print.PreparePrint ;;
    *) echo FileChooser.SaveFile ;;
  esac
}

# portal_pick DOC: the file the portal answers with: portal_file, in the
# folder of the case, or the one the action would type into the dialog.
portal_pick() {
  local named
  named=$(case_value portal_file)
  if [ -n "$named" ]; then
    realpath -m "$(dirname "$1")/$named"
    return
  fi
  case $(case_value action) in
    start-open-dialog) echo "$1" ;;
    open-export-pdf) export_file "$1" ;;
    open-save-as) save_as_file "$1" ;;
  esac
}

# The PDF Print hands the fake portal, which keeps it in the folder of the case.
printed_file() { echo "$1/printed.pdf"; }

# start_case_portal DIR DOC: the bus of the case and the fake portal on it.
start_case_portal() {
  local dir=$1 pick
  pick=$(portal_pick "$2")
  start_portal "$dir/portal.log" --respond "$(portal_response)" ${pick:+--file "$pick"} \
    --delay-ms "$(portal_delay_ms)" --printed "$(printed_file "$dir")"
}

# The settings a dialog of the portal or a case can change, in the config
# folder of the app: a case puts them back as it found them. backup.sh does
# not keep them.
PORTAL_USER_FILES=(default-folders.json new-document-format.json)

# A case that sets the format of new documents (new_document_format = ooxml
# or odf) writes it where the app reads it, before the app starts.
case_sets_user_files() { [ -n "$(case_value new_document_format)" ]; }

write_case_settings() {
  local format
  format=$(case_value new_document_format)
  [ -n "$format" ] || return 0
  mkdir -p "$CONFIG_DIR"
  printf '{"format": "%s"}' "$format" > "$CONFIG_DIR/new-document-format.json"
}

# keep_user_files DIR: a copy of each, or a note that it was not there.
keep_user_files() {
  local name
  mkdir -p "$1/user-before"
  for name in "${PORTAL_USER_FILES[@]}"; do
    rm -f "$1/user-before/$name" "$1/user-before/$name.absent"
    if [ -e "$CONFIG_DIR/$name" ]; then
      cp -p "$CONFIG_DIR/$name" "$1/user-before/$name"
    else
      : > "$1/user-before/$name.absent"
    fi
  done
}

put_back_user_files() {
  local name
  for name in "${PORTAL_USER_FILES[@]}"; do
    if [ -e "$1/user-before/$name.absent" ]; then
      rm -f "$CONFIG_DIR/$name"
      continue
    fi
    [ -e "$1/user-before/$name" ] && cp -p "$1/user-before/$name" "$CONFIG_DIR/$name"
  done
  return 0
}

# start-probe: the app starts with no document; on its start screen, the `do`
# of the case, then the probe.
probe_start_screen() {
  local dir=$1 log_file=$2
  if ! wait_for 60 start_screen_ready "$log_file"; then
    OBSERVED=no-start-screen
    return
  fi
  run_do "do" "$dir" || return 0
  probe_page "$dir"
}

# portal_calls METHOD: how many times the portal was called with METHOD, as
# FileChooser.SaveFile or Print.PreparePrint.
portal_calls() {
  local count
  count=$(grep -c "^call $1 " "$PORTAL_LOG" 2>/dev/null)
  echo "${count:-0}"
}

# portal_called_more METHOD COUNT: METHOD was called more than COUNT times.
portal_called_more() { [ "$(portal_calls "$1")" -gt "$2" ]; }

# portal_answered METHOD COUNT: the portal answered METHOD at least COUNT times.
portal_answered() {
  local count
  count=$(grep -c "^response $1 " "$PORTAL_LOG" 2>/dev/null)
  [ "${count:-0}" -ge "$2" ]
}

# portal_last METHOD: the last call to METHOD, without the names of the bus.
portal_last() {
  grep "^call $1 " "$PORTAL_LOG" 2>/dev/null | tail -1 | sed -E 's/^call //; s/ (sender|parent)=[^ ]*//g'
}

# Seconds the app gets after an answer with no file, to show that it took it.
NO_FILE_SECONDS=3

# came_of_no_file FILE LOG: what the app did with an answer that had no
# file, when it did something: opened a document or wrote FILE.
came_of_no_file() {
  if [ "$(case_value action)" = start-open-dialog ]; then
    [ "$(open_state "$2")" = ready ] && echo opened-without-file
    return
  fi
  [ -e "$1" ] && echo wrote-without-file
}

# kept_without_file PID FILE LOG: the portal answered with no file (a cancel,
# or success with an empty `uris`). The app must stay, open and write
# nothing, and take the keys of the action again: its dialog asks the portal
# once more. A crash on that answer is what #85 fixed.
kept_without_file() {
  local pid=$1 file=$2 log_file=$3 method did
  method=$(dialog_method)
  wait_for 20 portal_answered "$method" 1
  sleep "$NO_FILE_SECONDS"
  if process_gone "$pid"; then
    OBSERVED=crashed-without-file
    note "log: $(tail -n 1 "$log_file")"
    return
  fi
  if ! ask_until_dialog "$pid" 3 7; then
    OBSERVED=stuck-without-file
    note "windows: $(windows_report "$pid")"
    return
  fi
  wait_for 20 portal_answered "$method" 2
  sleep "$NO_FILE_SECONDS"
  if process_gone "$pid"; then
    OBSERVED=crashed-without-file
    return
  fi
  did=$(came_of_no_file "$file" "$log_file")
  OBSERVED=${did:-kept-without-file}
  note "portal asked again: $(portal_calls "$method") calls"
}

# --- printing through the portal -------------------------------------------------------

print_cancel_logged() { grep -q '\[PRINT\] system dialog: Ok(Cancelled)' "$1"; }

print_refusal_logged() { grep -q '\[EO\] Print: refused, another print is running' "$1"; }

# print_document PID DIR LOG: Ctrl+P prints without the panel. The app writes
# the PDF, then the print dialog of the portal opens; the fake portal accepts
# it and keeps what Print hands over, or cancels it.
print_document() {
  local pid=$1 dir=$2 log_file=$3
  if ! case_uses_portal; then
    OBSERVED=bad-case-file
    note "$(case_value action) needs dialog = \"portal-mock\""
    return
  fi
  # The PDF is written before the dialog: the first of a fresh install
  # builds the font cache first.
  if ! ask_until_dialog "$pid" 1 120; then
    OBSERVED=print-no-dialog
    note "log: $(grep -m1 '\[PRINT\]' "$log_file")"
    return
  fi
  note "portal: $(portal_last Print.PreparePrint)"
  [ "$(case_value action)" = open-print-twice ] && { refuse_second_print "$pid" "$log_file" || return; }
  if [ "$(portal_response)" = cancel ]; then
    print_cancelled "$log_file"
    return
  fi
  printed_by_portal "$dir" "$log_file"
}

# refuse_second_print PID LOG: Ctrl+P again while the print dialog of the
# first one is up (portal_delay_ms keeps it there). The app must refuse it
# with its notice and not ask the portal again. The notice is closed.
refuse_second_print() {
  local pid=$1 log_file=$2
  send_keys_to "$pid" ctrl+p
  if ! wait_for 10 print_refusal_logged "$log_file"; then
    OBSERVED=second-print-not-refused
    note "PreparePrint calls: $(portal_calls Print.PreparePrint)"
    return 1
  fi
  if ! wait_for 10 has_dialog "$pid"; then
    OBSERVED=second-print-refused-without-dialog
    return 1
  fi
  note "second print: '$(first_dialog_title "$pid")'"
  dismiss_dialogs "$pid"
  portal_called_more Print.PreparePrint 1 || return 0
  OBSERVED=second-print-asked
  return 1
}

# print_cancelled LOG: the dialog was cancelled: the app says so and hands
# the portal nothing to print, and opens no viewer.
print_cancelled() {
  local log_file=$1
  if ! wait_for 30 print_cancel_logged "$log_file"; then
    OBSERVED=print-cancel-not-logged
    note "log: $(grep -m1 '\[PRINT\] system dialog' "$log_file")"
    return
  fi
  OBSERVED=print-cancelled
  portal_called_more Print.Print 0 && OBSERVED=printed-after-cancel
  portal_called_more OpenURI.OpenFile 0 && OBSERVED=viewer-after-cancel
  return 0
}

# printed_by_portal DIR LOG: the dialog was accepted: Print must hand the
# portal the PDF, judged by pdf-text as an export is.
printed_by_portal() {
  local dir=$1 log_file=$2 printed
  printed=$(printed_file "$dir")
  if ! wait_for 60 portal_called_more Print.Print 0; then
    OBSERVED=print-not-sent
    note "log: $(grep -m1 '\[PRINT\] system dialog' "$log_file")"
    portal_called_more OpenURI.OpenFile 0 && note "the viewer was opened instead"
    return
  fi
  note "portal: $(portal_last Print.Print)"
  if ! has_content "$printed"; then
    OBSERVED=print-empty
    return
  fi
  check_pdf_text "$printed"
  OBSERVED=${OBSERVED/#exported-/printed-}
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
  if [ "$action" = open-save-as ]; then
    save_as_document "$pid" "$doc" "$log_file"
    return
  fi
  if [ "$action" = open-export-save ]; then
    export_and_save "$pid" "$doc" "$sha_before" "$log_file"
    return
  fi
  if [ "$action" = open-print ] || [ "$action" = open-print-twice ]; then
    print_document "$pid" "$(dirname "$doc")" "$log_file"
    return
  fi
  if [ "$action" = layout-live ]; then
    probe_document "$pid" "$(dirname "$doc")"
    return
  fi
  if [ "$action" = pptx-move-save ]; then
    . "$HERE/pptx-move.sh" || return 1
    slide_move_save "$pid" "$doc" "$source" "$sha_before" "$log_file"
    return
  fi
  if [ "$action" = layout-on-reopen ]; then
    probe_layout_on_reopen "$pid" "$doc" "$sha_before"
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
  if [ "$HARNESS_PLATFORM" = linux ] && [ "${6:-}" = pptx-edit-save ]; then
    pptx_edit_save "$pid" "$doc" "$source" "$sha_before" "$log_file"
    return
  fi
  if [ "$action" = open-edit-save ]; then
    if [ -n "$(case_value do)" ]; then
      run_do do "$(dirname "$doc")" || return
      sleep 1
    fi
    edit_document "$pid"
  fi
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
  local launch_file app_log profile="" layout_first_closed=false profile_saved_hash=""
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
  reason=$(portal_case_error)
  if [ -n "$reason" ]; then
    OBSERVED=bad-case-file
    note "$reason"
    record_case "$name" false "$(expected_outcome)" "" 0
    return
  fi
  expected=$(expected_outcome)
  dir=$OUT/$name
  source=$dir/source/$(case_value input)
  doc=$dir/$(case_value input)
  mkdir -p "$dir/source"
  # A new-save case starts from no file.
  if [ -n "$(case_value input)" ]; then
    if ! generate_input "$source" || ! generate_expected "$source"; then
      OBSERVED=no-input
      record_case "$name" false "$expected" "" $(( SECONDS - started ))
      return
    fi
    cp "$source" "$doc"
    sha_before=$(sha256_of "$doc")
  fi
  # Only a case that needs it starts the app with its inspector open.
  LAUNCH_ENV=()
  wants_inspector && mapfile -t LAUNCH_ENV < <(inspector_env)
  if [[ $(case_value action) = layout-on-reopen || $(case_value action) = layout-live ||
        $(case_value action) = pptx-move-save ]]; then
    if [ "$HARNESS_PLATFORM" != linux ] || ! profile=$(mktemp -d "${TMPDIR:-/tmp}/eol-layout.XXXXXXXX"); then
      OBSERVED=layout-profile-unavailable
      record_case "$name" false "$expected" "" $(( SECONDS - started ))
      return
    fi
    LAUNCH_ENV+=("HOME=$profile" "XDG_DATA_HOME=$profile/data" "XDG_CONFIG_HOME=$profile/config"
                 "XDG_CACHE_HOME=$profile/cache" "XDG_STATE_HOME=$profile/state")
  fi
  # A case with the fake portal starts the app on the bus of that portal.
  LAUNCH_BUS=(dbus-run-session --)
  if case_uses_portal; then
    if ! start_case_portal "$dir" "$doc"; then
      OBSERVED=portal-not-started
      note "fake portal: $(tail -n 1 "$dir/portal.log.err" 2>/dev/null)"
      stop_portal
      record_case "$name" false "$expected" "" $(( SECONDS - started ))
      return
    fi
    LAUNCH_BUS=()
    mapfile -t -O "${#LAUNCH_ENV[@]}" LAUNCH_ENV < <(portal_env)
  fi
  if case_uses_portal || case_sets_user_files; then
    keep_user_files "$dir"
    write_case_settings
  fi
  # A start-open-dialog case starts with no document and opens it from there.
  launch_file=$doc
  LAUNCH_ARGS=()
  case $(case_value action) in
    start-open-dialog|start-probe) launch_file="" ;;
    new-save) launch_file=""; LAUNCH_ARGS=(--new-document "$(case_value new_document)") ;;
  esac
  app_log=$(first_app_log "$dir")
  if [ -n "$profile" ] && ! pid=$(launch_layout "$launch_file" "$app_log" "$profile"); then
    OBSERVED=launch-failed
  elif [ -z "$profile" ] && ! pid=$(launch_first "$launch_file" "$app_log"); then
    OBSERVED=launch-failed
    pid=$(app_pids | head -1)
  elif [ "$(case_value action)" = start-probe ]; then
    probe_start_screen "$dir" "$app_log"
  elif [ "$(case_value action)" = new-save ]; then
    state=$(wait_open "$app_log" 120)
    case $state in
      ready) save_new_document "$pid" "$dir" "$app_log" ;;
      failed) OBSERVED=new-document-failed ;;
      *) OBSERVED=open-timeout ;;
    esac
  elif [ -n "$launch_file" ] || open_with_dialog "$pid" "$doc" "$app_log"; then
    state=$(wait_open "$app_log" 120)
    case $state in
      failed)
        observe_rejection "$pid" "$doc" "$sha_before" "$app_log"
        probe_after_rejection "$pid" "$dir"
        ;;
      ready) observe_open_document "$pid" "$doc" "$source" "$sha_before" "$app_log" "$name" ;;
      *) OBSERVED=open-timeout ;;
    esac
  fi
  # A case that started the app again leaves that one to close.
  $layout_first_closed && pid=""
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
  if [ -n "$profile" ] && ! layout_owns_pid "$pid" "$profile"; then
    pid=""
    ok=false
    [ "$OBSERVED" != "$expected" ] || OBSERVED=layout-process-lost
  fi
  if [ -n "$pid" ]; then
    dismiss_dialogs "$pid"
    local closed
    closed=$(close_app "$pid" "$(close_wait)")
    [ "$closed" = closed ] || note "app close: $closed"
  fi
  case_uses_portal && stop_portal
  if case_uses_portal || case_sets_user_files; then
    put_back_user_files "$dir"
  fi
  if [ -n "$profile" ]; then
    # A layout probe never writes. The slide drag writes once before reopening.
    if [ "$(case_value action)" = pptx-move-save ] && [ "$ok" = true ] && file_changed "$doc" "$profile_saved_hash"; then
      OBSERVED=slide-file-changed
      ok=false
    elif [ "$(case_value action)" != pptx-move-save ] && file_changed "$doc" "$sha_before"; then
      OBSERVED=layout-file-changed
      ok=false
    elif [ "$ok" = true ] && [ "${closed:-}" != closed ]; then
      OBSERVED=layout-close-failed
      ok=false
    elif [ "$ok" = true ] && { [ -z "$shot" ] || [ ! -s "$OUT/$shot" ]; }; then
      OBSERVED=layout-screenshot-unavailable
      ok=false
    fi
    if [ -n "$pid" ] && wait_for 5 process_gone "$pid"; then
      rm -rf -- "$profile"
    else
      note "layout profile retained because process exit was not confirmed"
      ok=false
    fi
  else
    clear_new_recovery
  fi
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
  if [ -n "$DEB" ]; then
    check_release target "$DEB"
    ensure_installed "$DEB"
    if [ "${HARNESS_MODE:-}" = release ]; then
      check_release target "$DEB" "$(installed_version)" "$APP_BIN" "$(deb_binary_sha256 "$DEB")"
    fi
  fi
  check_app_installed
  [ -n "$PREVIOUS_DEB" ] && unpack_previous "$PREVIOUS_DEB"
  log_pdftotext
  log_pdf_structure_tools
  log_validators
  log_portal_tools
  # A run that stops in the middle of a case leaves no fake portal behind.
  trap stop_portal EXIT
  $KEEP_DISPLAY || trap 'stop_portal; stop_display' EXIT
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
