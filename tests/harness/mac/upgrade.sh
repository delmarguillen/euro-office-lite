#!/bin/bash
# mac/upgrade.sh --to DMG [--from DMG | --from-release TAG] [--from-id ID] [--to-id ID]
#                [--rounds "ROUND..."] [--reset-state] [--out DIR]
#
# ../upgrade.sh for macOS: installs the app of an earlier disk image in
# /Applications, leaves user state with it, replaces the app with the one of
# the new disk image, as dragging it there and choosing Replace does, and
# checks with the new version that the state is still there. The options, the
# rounds, OUT/ROUND/upgrade.json and the exit status are those of ../upgrade.sh.
#
# What differs from Linux:
# - Recover is pressed by its accessible name, and the recovered document is
#   saved under another name with Save As: the typed word must be in the
#   saved copy. macOS gives no way to ask the page for its text.
# - The setting is default-folders.json, checked in the config folder of the
#   new identifier: no start of the app on macOS logs a setting it read.

# ../run.sh keeps a case in an associative array (bash 4); macOS has bash 3.2.
if [ "${BASH_VERSINFO[0]}" -lt 4 ]; then
  for candidate in /opt/homebrew/bin/bash /usr/local/bin/bash; do
    [ -x "$candidate" ] && exec "$candidate" "$0" "$@"
  done
  echo "[harness] mac/upgrade.sh needs bash 4 or later (brew install bash)" >&2
  exit 2
fi

MAC_UPGRADE_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
. "$MAC_UPGRADE_DIR/../upgrade.sh"
. "$MAC_UPGRADE_DIR/lib.sh"

SETTING_FILE=default-folders.json
# The sha256 the settings file was written with.
SETTING_SHA=""

# --- where a version keeps its state ------------------------------------------------

config_dir_of() { echo "$HOME/Library/Application Support/$1"; }
cache_root() { echo "$HOME/Library/Caches"; }

state_dirs_of() {
  config_dir_of "$1"
  echo "$(cache_root)/$1"
  echo "$HOME/Library/WebKit/$1"
}

# temp_layout.rs: versions before 0.18.6 kept their root in /tmp on macOS.
legacy_temp_root() { echo "/tmp/euro-office-lite-$(id -u)"; }

release_asset_pattern() {
  case $(uname -m) in
    arm64|aarch64) echo '_aarch64\.dmg$' ;;
    *) echo '_x86_64\.dmg$' ;;
  esac
}

package_binary_sha256() { dmg_binary_sha256 "$1"; }

# install_package DMG: replaces the app in /Applications with the one of DMG.
install_package() {
  local dmg=$1 mnt app
  log "installing $(basename "$dmg")"
  mnt=$(dmg_attach "$dmg") || die "hdiutil could not mount $dmg"
  app=$(dmg_app "$mnt")
  if [ -z "$app" ]; then
    dmg_detach "$mnt"
    die "no app in $dmg"
  fi
  rm -rf "${APP_DIR:?}"
  ditto "$app" "$APP_DIR" || { dmg_detach "$mnt"; die "ditto failed"; }
  dmg_detach "$mnt"
  APP_BIN=$(bundle_binary "$APP_DIR") || die "$APP_DIR has no Info.plist"
}

# --- the log of a start ---------------------------------------------------------------

# The folders an instance of either version can keep its js-debug log in.
log_dirs() {
  { echo "$(cache_root)/$FROM_ID/tmp"; echo "$(cache_root)/$TO_ID/tmp"; legacy_temp_root; } | sort -u
}

# start_log_follower OUT: one follower per folder a log can be in; the first
# also copies what open --stdout and --stderr write.
start_log_follower() {
  local out=$1 dir files=("$out.stdout" "$out.stderr")
  while IFS= read -r dir; do
    python3 -I "$MAC_DIR/follow_log.py" "$out" "$out.pid" "$dir" "${files[@]}" >/dev/null 2>&1 </dev/null &
    echo $! >> "$FOLLOWERS_FILE"
    files=()
  done < <(log_dirs)
}

begin_session() {
  FOLLOWERS_FILE=$BASE_OUT/.log-followers
  : > "$FOLLOWERS_FILE"
}

end_session() { stop_log_followers; }

# --- the setting ----------------------------------------------------------------------

# Written as the Settings panel writes it, with the documents of the round as
# the documents folder.
seed_setting() {
  local dir
  dir=$(config_dir_of "$FROM_ID")
  mkdir -p "$dir"
  printf '{"documents": %s, "templates": null}' "$(json_str "$OUT/documents")" > "$dir/$SETTING_FILE"
  SETTING_SHA=$(sha256_of "$dir/$SETTING_FILE")
}

note_old_setting() { OLD_SETTING="$SETTING_FILE written, sha256 $SETTING_SHA"; }

# The settings file is still in the config folder of the new identifier, as
# it was written.
check_setting() {
  local file have ok=false
  file=$(config_dir_of "$TO_ID")/$SETTING_FILE
  have=$(sha256_of "$file")
  [ -n "$have" ] && [ "$have" = "$SETTING_SHA" ] && ok=true
  record_check setting-kept "$ok" "$file: sha256 ${have:-missing}, written with $SETTING_SHA"
}

# --- recovery ---------------------------------------------------------------------------

# recovered_text PID DIR LOG: presses Recover by its accessible name, waits
# for the editor and saves the document under another name with Save As: a
# recovered document is not saved over its file. Sets OBSERVED to
# state-as-expected when the typed word is in the saved copy.
recovered_text() {
  local pid=$1 log_file=$3 copy=$OUT/recovered.docx
  if ! press_button "$pid" Recover; then
    OBSERVED=recover-not-pressed
    return
  fi
  if [ "$(wait_open "$log_file" 120)" != ready ]; then
    OBSERVED=recovery-not-opened
    return
  fi
  note "log: $(grep -m1 -o '\[RECOVER\] replay n=[0-9]*' "$log_file")"
  # The recorded changes are applied after the editor says it is ready.
  sleep 3
  save_as_named "$pid" "$copy" "$log_file" || return 0
  CASE[match_1]="word/document.xml $TYPED"
  check_zip_match "$copy"
  [ "$OBSERVED" = saved-as-expected ] && OBSERVED=state-as-expected
}

mac_journey_preflight() {
  local round keeps=0
  for round in $ROUNDS; do
    [ "$round" != keep ] || keeps=$(( keeps + 1 ))
  done
  [ "$keeps" -eq 1 ] && [ "$FROM_ID" = "$DEFAULT_ID" ] && [ "$TO_ID" = "$DEFAULT_ID" ] ||
    die "Mac journeys require one keep and the default app identity"
  [ -f "$FROM" ] && [ -f "$TO" ] && [ -z "$FROM_RELEASE" ] ||
    die "Mac journeys require explicit --from and --to DMGs"
  python3 "$HERE/journey_macos.py" --preflight "$FROM" "$TO" || die "Mac journey preflight failed"
}

upgrade_main "$@"
