#!/bin/bash
# upgrade.sh --to FILE [--from FILE | --from-release TAG] [--from-id ID] [--to-id ID]
#            [--rounds "ROUND..."] [--reset-state] [--keep-display] [--out DIR]
#
# Installs an earlier version of the app, leaves user state with it (three
# recent files, a document to recover and a setting), installs the new package
# over it without uninstalling, and checks with the new version that the
# state is still there. Writes OUT/ROUND/upgrade.json for each round.
#
# --from is the package of the earlier version; without it the asset of the
# release --from-release names (v0.18.6-alpha by default) is downloaded and
# checked against its digest (fetch_release.py). --from-id and --to-id are the
# identifiers of the two versions, whose folders hold the state: the same
# unless the new version changes it. What is checked is read from the log of
# the new version, except the recent files: recent-files.json of --to-id.
#
# --rounds lists the rounds, each a whole run from the earlier version:
# "keep" (the default) is the test itself. "lose-recent", "lose-recover" and
# "lose-setting" remove that part of the state between the two installs, as a
# migration that loses it would; such a round is ok only when the checks of
# that part fail and the others pass, which shows the test sees the loss.
# --reset-state removes the state of both identifiers before each round, for
# a machine that is thrown away after the run; without it the script stops
# when there is state. On a machine with a user, save it before with backup.sh.
# Exit status: 0 every check of every round went as expected, 1 some did not,
# 2 the test could not run.

UPGRADE_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
. "$UPGRADE_DIR/run.sh"

DEFAULT_RELEASE=v0.18.6-alpha
DEFAULT_ID=org.euro-office.lite

FROM=""
FROM_RELEASE=""
TO=""
FROM_ID=$DEFAULT_ID
TO_ID=""
ROUNDS=keep
RESET_STATE=false
# The part of the state the round under way removes, or nothing.
LOSE=""
# The folder --out names; OUT is the folder of the round under way.
BASE_OUT=""

# The word typed into the document that is killed, looked for after Recover.
TYPED=Harness75upgrade
# The file of the setting in the config folder, what the title bar setting is
# set to in it, and how the log of a start names it.
SETTING_FILE=title-bar.json
TITLE_BAR_JSON='{
  "titleBar": "system"
}'
TITLE_BAR_LINE='title bar mode=System source=setting'
RECENT_LINE='\[RECENT\] editor list sent: entries='

usage() {
  die "usage: upgrade.sh --to FILE [--from FILE | --from-release TAG] [--from-id ID] [--to-id ID] [--rounds \"keep lose-recent lose-recover lose-setting\"] [--reset-state] [--keep-display] [--out DIR]"
}

# An identifier names folders that --reset-state removes: it must be a plain name.
check_identifier() {
  [[ $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "not an identifier: '$1'"
}

check_rounds() {
  local round
  [ -n "$ROUNDS" ] || usage
  for round in $ROUNDS; do
    case $round in
      keep|lose-recent|lose-recover|lose-setting) ;;
      *) die "unknown round $round" ;;
    esac
  done
}

parse_upgrade_args() {
  while [ $# -gt 0 ]; do
    case $1 in
      --from) FROM=$2; shift ;;
      --from-release) FROM_RELEASE=$2; shift ;;
      --to) TO=$2; shift ;;
      --from-id) FROM_ID=$2; shift ;;
      --to-id) TO_ID=$2; shift ;;
      --rounds) ROUNDS=$2; shift ;;
      --reset-state) RESET_STATE=true ;;
      --keep-display) KEEP_DISPLAY=true ;;
      --out) OUT=$2; shift ;;
      *) usage ;;
    esac
    shift
  done
  [ -n "$TO" ] || usage
  [ -n "$TO_ID" ] || TO_ID=$FROM_ID
  check_identifier "$FROM_ID"
  check_identifier "$TO_ID"
  check_rounds
  [ -n "$OUT" ] || OUT=${HARNESS_WORK:-$HOME/eol-harness-work}/upgrade-$(date +%Y%m%d-%H%M%S)
}

# --- where a version keeps its state: one folder per identifier -------------------

config_dir_of() { echo "${XDG_CONFIG_HOME:-$HOME/.config}/$1"; }
cache_root() { echo "${XDG_CACHE_HOME:-$HOME/.cache}"; }

# Every folder a version with the identifier ID writes to.
state_dirs_of() {
  config_dir_of "$1"
  echo "$(cache_root)/$1"
  echo "${XDG_DATA_HOME:-$HOME/.local/share}/$1"
}

# The folder of the system's temp folder where versions before 0.18.6 kept
# their logs and the folders of their instances.
legacy_temp_root() { echo "${TMPDIR:-/tmp}/euro-office-lite-$(id -u)"; }

# How the asset of a release is named for this system.
release_asset_pattern() {
  case $(uname -m) in
    aarch64|arm64) echo '_arm64\.deb$' ;;
    *) echo '_amd64\.deb$' ;;
  esac
}

package_binary_sha256() { deb_binary_sha256 "$1"; }

# install_package FILE: installs FILE over what is there, without uninstalling.
install_package() {
  local package
  package=$(readlink -f "$1")
  log "installing $(basename "$package")"
  sudo -n apt-get install -y --reinstall --allow-downgrades "$package" >>"$OUT/apt.log" 2>&1 ||
    die "apt-get failed, see $OUT/apt.log"
}

# instance_log PID: the js-debug log of the app process PID, in whatever
# folder its version keeps it: the name carries the pid, no identifier.
instance_log() {
  find "$(cache_root)" "$(legacy_temp_root)" -maxdepth 3 -name "js-debug-*-$1.log" 2>/dev/null | head -1
}

# Whether a file is in the cache of the user, where 0.18.6 moved the logs.
in_user_cache() { [[ $1 == "$(cache_root)"/* ]]; }

# What a run needs around its rounds: here the X display of the harness.
begin_session() { start_display; }
end_session() { $KEEP_DISPLAY || stop_display; }

# --- preparing ------------------------------------------------------------------

all_state_dirs() {
  { state_dirs_of "$FROM_ID"; state_dirs_of "$TO_ID"; legacy_temp_root; } | sort -u
}

existing_state() {
  local dir
  while IFS= read -r dir; do
    [ -e "$dir" ] && echo "$dir"
  done < <(all_state_dirs)
}

check_state_free() {
  local running found dir
  running=$(app_pids | tr '\n' ' ')
  [ -z "$running" ] || die "the app is already running (pids $running)"
  found=$(existing_state)
  [ -n "$found" ] || return 0
  $RESET_STATE || die "the app has state here: save it with backup.sh and pass --reset-state. Found: $(tr '\n' ' ' <<< "$found")"
  while IFS= read -r dir; do
    log "removing $dir"
    rm -rf -- "$dir"
  done <<< "$found"
}

# Sets FROM to the package of the earlier version, downloading it when only
# its release is named.
resolve_from() {
  if [ -n "$FROM" ]; then
    [ -f "$FROM" ] || die "no package at $FROM"
    return
  fi
  [ "${HARNESS_MODE:-}" != release ] || die "official upgrades require --from"
  FROM=$(python3 -I "$UPGRADE_DIR/fetch_release.py" "${FROM_RELEASE:-$DEFAULT_RELEASE}" "$(release_asset_pattern)" "$BASE_OUT/previous") ||
    die "the release ${FROM_RELEASE:-$DEFAULT_RELEASE} could not be downloaded"
}

DOC_A=""
DOC_B=""
DOC_KILLED=""

make_documents() {
  local name
  mkdir -p "$OUT/documents"
  for name in recent-a recent-b killed; do
    python3 -I "$UPGRADE_DIR/gen/mkdocx.py" "$OUT/documents/$name.docx" 2 || die "gen/mkdocx.py failed"
  done
  DOC_A=$OUT/documents/recent-a.docx
  DOC_B=$OUT/documents/recent-b.docx
  DOC_KILLED=$OUT/documents/killed.docx
}

# --- leaving state with the earlier version ----------------------------------------

# How the earlier version reads the setting, or nothing when it has none.
OLD_SETTING=""

# The setting is written as the Settings panel writes it: the panel only
# offers it on Wayland, and the harness runs on X11.
seed_setting() {
  local dir
  dir=$(config_dir_of "$FROM_ID")
  mkdir -p "$dir"
  printf '%s' "$TITLE_BAR_JSON" > "$dir/$SETTING_FILE"
}

# note_old_setting PID: sets OLD_SETTING to what the log of that start of the
# earlier version says about the setting, when it reads it.
note_old_setting() {
  local startup
  startup=$(instance_log "$1")
  grep -q "$TITLE_BAR_LINE" "$startup" 2>/dev/null || return 0
  OLD_SETTING=$(grep -m1 "$TITLE_BAR_LINE" "$startup")
}

# open_and_close DOC LOG: opens DOC with the installed app and closes it, so
# the app records it as a recent file. Prints the pid the app had.
open_and_close() {
  local doc=$1 log_file=$2 pid closed
  pid=$(launch_app "$doc" "$log_file") || die "the earlier version did not start on $(basename "$doc")"
  [ "$(wait_open "$log_file" 120)" = ready ] || die "the earlier version did not open $(basename "$doc")"
  sleep 3
  closed=$(close_app "$pid")
  [ "$closed" = closed ] || die "the earlier version did not close by itself ($closed)"
  echo "$pid"
}

seed_recent() {
  local pid
  pid=$(open_and_close "$DOC_A" "$OUT/old-recent-a.log") || exit 2
  note_old_setting "$pid"
  log "earlier version, setting: ${OLD_SETTING:-it does not read $SETTING_FILE}"
  open_and_close "$DOC_B" "$OUT/old-recent-b.log" >/dev/null || exit 2
}

# Opens the third document, types into it, waits for the app to record the
# change and kills the app: it is then a recent file and a document to recover.
seed_recover() {
  local log_file=$OUT/old-killed.log pid session changes
  CONFIG_DIR=$(config_dir_of "$FROM_ID")
  pid=$(launch_app "$DOC_KILLED" "$log_file") || die "the earlier version did not start on killed.docx"
  [ "$(wait_open "$log_file" 120)" = ready ] || die "the earlier version did not open killed.docx"
  sleep 3
  wait_for 10 has_recovery_session "$log_file" || die "the earlier version began no recovery session"
  session=$(recovery_session "$log_file")
  changes=$(recovery_changes "$session")
  edit_document "$pid"
  wait_for 30 has_content "$changes" || die "the earlier version recorded no change in $changes"
  wait_file_settled "$changes"
  log "earlier version, recovery session $session: $(wc -c < "$changes") bytes of changes"
  log "earlier version, recent files: $(grep -o "$RECENT_LINE[0-9]*" "$log_file" | tail -1)"
  kill -9 "$pid"
  wait_for 10 process_gone "$pid"
}

# --- losing a part of the state, as a bad migration would ---------------------------

lose_state() {
  local dir path
  dir=$(config_dir_of "$FROM_ID")
  if [ "${HARNESS_MODE:-}" = release ]; then
    case $LOSE in
      recent)
        path=$dir/recent-files.json
        python3 -I "$UPGRADE_DIR/recent_kept.py" "$path" "$DOC_A" "$DOC_B" "$DOC_KILLED" ||
          die "recent files were not seeded"
        ;;
      recover) path=$dir/recover ;;
      setting) path=$dir/$SETTING_FILE ;;
      *) return 0 ;;
    esac
    [ -s "$path" ] || die "missing state before loss: $path"
  fi
  case $LOSE in
    recent) rm -f -- "$dir/recent-files.json" ;;
    recover) rm -rf -- "$dir/recover" ;;
    setting) rm -f -- "$dir/$SETTING_FILE" ;;
    *) return 0 ;;
  esac
  if [ "${HARNESS_MODE:-}" = release ] && [ -e "$path" ]; then
    die "could not remove $path"
  fi
  log "removed the $LOSE part of the state of $FROM_ID"
}

# --- checks ---------------------------------------------------------------------

CHECKS=()
UNEXPECTED=0

# The checks that must fail when a part of the state was removed.
checks_lost_with() {
  case $1 in
    recent) echo "recent-kept" ;;
    recover) echo "recover-offered recover-text" ;;
    setting) echo "setting-kept" ;;
  esac
}

expected_ok() {
  case " $(checks_lost_with "$LOSE") " in
    *" $1 "*) echo false ;;
    *) echo true ;;
  esac
}

# record_check NAME OK DETAIL
record_check() {
  local name=$1 ok=$2 detail=$3 expected
  expected=$(expected_ok "$name")
  [ "$ok" = "$expected" ] || UNEXPECTED=$(( UNEXPECTED + 1 ))
  CHECKS+=("{\"check\": $(json_str "$name"), \"ok\": $ok, \"expected_ok\": $expected, \"detail\": $(json_str "$detail")}")
  log "$name: ok=$ok expected=$expected: $detail"
}

# A check that does not apply counts as it was expected to go.
record_not_applicable() {
  local expected
  expected=$(expected_ok "$1")
  CHECKS+=("{\"check\": $(json_str "$1"), \"ok\": $expected, \"expected_ok\": $expected, \"skipped\": true, \"detail\": $(json_str "$2")}")
  log "$1: does not apply: $2"
}

OLD_SHA=""

check_binary() {
  local want have ok=false
  want=$(package_binary_sha256 "$TO")
  have=$(installed_sha256)
  [ "$have" = "$want" ] && [ "$have" != "$OLD_SHA" ] && ok=true
  record_check binary-is-new "$ok" "installed $have, new package $want, earlier version $OLD_SHA"
}

# The start screen of the new version gets the killed document to offer.
check_recover_offered() {
  local log_file=$1 offered=""
  wait_for 60 has_recovery_candidates "$log_file" && offered=$(recovery_candidates "$log_file")
  if [ "${offered:-0}" -ge 1 ]; then
    record_check recover-offered true "log: [RECOVER] candidates=$offered"
    return 0
  fi
  record_check recover-offered false "log: [RECOVER] candidates=${offered:-not logged}"
  return 1
}

# recovered_text PID DIR LOG: presses Recover on the start screen, through
# the page, and asks the editor for its text. Sets OBSERVED to
# state-as-expected when the typed word is there.
recovered_text() { recover_and_probe "$2" "$3"; }

check_recover_text() {
  local pid=$1 dir=$2 log_file=$3 ok=false
  OBSERVED=""
  DETAIL=""
  recovered_text "$pid" "$dir" "$log_file"
  [ "$OBSERVED" = state-as-expected ] && ok=true
  record_check recover-text "$ok" "$OBSERVED; $DETAIL"
}

# The log of a start names the setting it read from the folder of the app.
check_setting() {
  local startup=$1 line
  if [ -z "$OLD_SETTING" ]; then
    record_not_applicable setting-kept "the earlier version does not read $SETTING_FILE"
    return
  fi
  line=$(grep -m1 "$TITLE_BAR_LINE" "$startup" 2>/dev/null)
  if [ -n "$line" ]; then
    record_check setting-kept true "log: $line"
    return
  fi
  record_check setting-kept false "the log of the new version has no '$TITLE_BAR_LINE'"
}

# 0.18.6 keeps its logs in the cache of the user, not in the temp folder.
check_log_place() {
  local startup=$1 ok=false
  [ -n "$startup" ] && in_user_cache "$startup" && ok=true
  record_check log-in-cache "$ok" "log of the new version: ${startup:-not found}"
}

# The new version did not start: every check of its start is recorded as
# failed, so that no round, lose-recover included, passes without it.
record_start_failed() {
  local reason="the new version did not start with no document"
  record_check started false "$reason"
  record_check recover-offered false "$reason"
  record_check recover-text false "$reason"
  record_check recent-kept false "$reason"
  record_check setting-kept false "$reason"
  record_check log-in-cache false "$reason"
}

# The three documents the earlier version opened are all in the recent files
# of the new version. Read on its first start, before Recover or an open adds
# an entry that could stand in for a lost one.
check_recent_kept() {
  local store detail status=0 ok=false
  store=$(config_dir_of "$TO_ID")/recent-files.json
  detail=$(python3 -I "$UPGRADE_DIR/recent_kept.py" "$store" "$DOC_A" "$DOC_B" "$DOC_KILLED") || status=$?
  [ "$status" -eq 0 ] && ok=true
  if [ "${HARNESS_MODE:-}" = release ] && [ "$status" -gt 1 ]; then
    die "recent files probe failed"
  fi
  record_check recent-kept "$ok" "$detail"
}

# Starts the new version with no document: recovery, the recent files, the
# setting and where the log is.
check_start_screen() {
  local dir=$OUT/new-start log_file=$OUT/new-start/app.log pid="" offered=true startup closed
  mkdir -p "$dir"
  mapfile -t LAUNCH_ENV < <(inspector_env)
  pid=$(launch_app "" "$log_file") || pid=""
  LAUNCH_ENV=()
  if [ -z "$pid" ]; then
    record_start_failed
    return
  fi
  record_check started true "pid $pid"
  check_recover_offered "$log_file" || offered=false
  check_recent_kept
  if $offered; then
    check_recover_text "$pid" "$dir" "$log_file"
  else
    record_check recover-text false "nothing was offered to recover"
  fi
  startup=$(instance_log "$pid")
  check_setting "$startup"
  check_log_place "$startup"
  screenshot "$dir/screen.png"
  if [ "${HARNESS_F1:-}" = 1 ] && [ "${OUT##*/}" = keep ]; then
    python3 "$HERE/font_journey.py" first "$OUT" "$pid" || font_error=1
  fi
  dismiss_dialogs "$pid"
  closed=$(close_app "$pid" 5)
  log "new version closed after the start screen: $closed"
}

# --- result ---------------------------------------------------------------------

write_upgrade_result() {
  local file=$OUT/upgrade.json started=$1 i verdict=ok
  [ "$UNEXPECTED" -eq 0 ] || verdict=failed
  {
    echo "{"
    echo "  \"date\": $(json_str "$(iso_now)"),"
    echo "  \"from\": $(json_str "$(basename "$FROM")"),"
    echo "  \"from_binary_sha256\": $(json_str "$OLD_SHA"),"
    echo "  \"to\": $(json_str "$(basename "$TO")"),"
    echo "  \"to_binary_sha256\": $(json_str "$(installed_sha256)"),"
    echo "  \"from_id\": $(json_str "$FROM_ID"),"
    echo "  \"to_id\": $(json_str "$TO_ID"),"
    echo "  \"lost\": $(json_str "$LOSE"),"
    echo "  \"verdict\": $(json_str "$verdict"),"
    echo "  \"seconds\": $(( SECONDS - started )),"
    echo "  \"checks\": ["
    for (( i = 0; i < ${#CHECKS[@]}; i++ )); do
      local comma=,
      [ $(( i + 1 )) -eq ${#CHECKS[@]} ] && comma=""
      echo "    ${CHECKS[$i]}$comma"
    done
    echo "  ]"
    echo "}"
  } > "$file"
  echo "$file"
}

# What the document steps of run.sh read from a case file.
set_document_steps() {
  CASE=(
    [keys_before]="ctrl+End"
    [type]=" $TYPED"
    [do_after_restart]="start-click.js recover"
    [probe]="word-text.js"
    [match_1]="^text=.*$TYPED"
  )
}

# The rounds whose checks did not go as expected.
FAILED_ROUNDS=""

install_checked() {
  local role=$1 file=$2 digest
  check_release "$role" "$file"
  install_package "$file"
  if [ "${HARNESS_MODE:-}" = release ]; then
    digest=$(package_binary_sha256 "$file") || die "cannot read the package binary"
    check_release "$role" "$file" "$(installed_version)" "$APP_BIN" "$digest"
  fi
}

# run_round ROUND: the earlier version, the state, the new version over it
# and the checks, in the folder of the round.
run_round() {
  local round=$1 started=$SECONDS font_error=0
  LOSE=${round#lose-}
  [ "$round" = keep ] && LOSE=""
  OUT=$BASE_OUT/$round
  CHECKS=()
  UNEXPECTED=0
  OLD_SETTING=""
  log "round $round"
  mkdir -p "$OUT" || die "cannot create $OUT"
  check_state_free
  set_document_steps
  make_documents

  install_checked previous "$FROM"
  OLD_SHA=$(installed_sha256)
  log "earlier version: $(installed_version), binary sha256 $OLD_SHA"
  if [ "$round" = keep ] && [ "${HARNESS_F1:-}" = 1 ]; then
    [ "${HARNESS_JOURNEYS:-}" = 1 ] || die "F1 requires journeys"
    python3 "$HERE/font_journey.py" previous "$OUT" || die "incomplete F1 preparation"
  fi
  seed_setting
  seed_recent
  seed_recover
  lose_state

  install_checked target "$TO"
  log "new version: $(installed_version), binary sha256 $(installed_sha256)"
  check_binary
  check_start_screen
  write_upgrade_result "$started"
  [ "$font_error" = 0 ] || die "first upgraded font generation not verified"
  [ "$UNEXPECTED" -eq 0 ] || FAILED_ROUNDS="$FAILED_ROUNDS $round"
  if [ "$round" = keep ] && [ "${HARNESS_JOURNEYS:-}" = 1 ]; then
    [ "$UNEXPECTED" -eq 0 ] || die "editor journeys require a successful keep round"
    [ -z "$(app_pids)" ] || die "previous process still running"
    if [ "${HARNESS_F1:-}" = 1 ]; then
      python3 "$HERE/font_journey.py" target "$OUT" || die "incomplete F1 export"
    fi
    if [ "$HARNESS_PLATFORM" = macos ]; then
      python3 "$HERE/journey_macos.py" "$OUT" "$FROM" "$TO" || die "editor journeys incomplete"
    else
      python3 "$HERE/journey.py" "$OUT" || die "editor journeys incomplete"
    fi
  fi
}

upgrade_main() {
  local round
  parse_upgrade_args "$@"
  if [ "${HARNESS_JOURNEYS:-}" = 1 ] && [ "$HARNESS_PLATFORM" = macos ]; then
    mac_journey_preflight
  elif [ "${HARNESS_JOURNEYS:-}" = 1 ]; then
    case "$HARNESS_PLATFORM/${HARNESS_ARCH:-}/${HARNESS_MODE:-}" in
      linux/x86_64/release|linux/aarch64/release) ;;
      *) die "editor journeys require official Linux x64 or ARM64 packages" ;;
    esac
    [ "$(uname -m)" = "$HARNESS_ARCH" ] || die "editor journeys require the native architecture"
    [[ " $ROUNDS " == *" keep "* ]] || die "editor journeys require keep"
    for tool in pdftotext pdffonts pdftoppm import; do
      command -v "$tool" >/dev/null || die "editor journeys need $tool"
    done
  fi
  mkdir -p "$OUT" || die "cannot create $OUT"
  BASE_OUT=$(cd "$OUT" && pwd)
  [ -f "$TO" ] || die "no package at $TO"
  resolve_from
  if [ "${HARNESS_JOURNEYS:-}" = 1 ] && [ "$HARNESS_PLATFORM" != macos ]; then
    python3 "$HERE/journey.py" --preflight "$FROM" "$TO" || die "pilot preflight failed"
  fi
  trap end_session EXIT
  begin_session
  for round in $ROUNDS; do
    run_round "$round"
  done
  [ -z "$FAILED_ROUNDS" ] && return 0
  log "rounds that did not go as expected:$FAILED_ROUNDS"
  exit 1
}

# mac/upgrade.sh sources this file and runs upgrade_main with its own system side.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  upgrade_main "$@"
fi
