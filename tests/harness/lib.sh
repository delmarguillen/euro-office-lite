# lib.sh: helpers shared by the harness scripts. Sourced, never run on its own.

APP_BIN=/usr/bin/euro-office-lite
APP_PACKAGE=euro-office-lite
# pgrep -x compares the kernel's 15-character process name.
APP_PROC=euro-office-lit
CONFIG_DIR=$HOME/.config/org.euro-office.lite
HARNESS_DISPLAY=${HARNESS_DISPLAY:-:99}
# The name a case file gives this system in its `platforms`, and the one the
# detail of a skipped case shows.
HARNESS_PLATFORM=linux
PLATFORM_LABEL=Linux
# The remote inspector of WebKitGTK, for the cases that ask the page for its
# state: the port that lists the page and the one of the socket.
HARNESS_INSPECT_PORT=${HARNESS_INSPECT_PORT:-3000}
HARNESS_INSPECT_SOCKET_PORT=${HARNESS_INSPECT_SOCKET_PORT:-2999}

log() { echo "[harness] $*" >&2; }
die() { log "$*"; exit 2; }

x() { DISPLAY=$HARNESS_DISPLAY "$@"; }

iso_now() { date -Is; }

# wait_for SECONDS COMMAND...: retries COMMAND every half second.
wait_for() {
  local tries=$(( $1 * 2 ))
  shift
  local i
  for (( i = 0; i < tries; i++ )); do
    "$@" && return 0
    sleep 0.5
  done
  return 1
}

sha256_of() {
  [ -f "$1" ] || return 0
  local sum
  read -r sum _ < <(sha256sum "$1")
  echo "$sum"
}

installed_version() { dpkg-query -W -f='${Version}' "$APP_PACKAGE" 2>/dev/null; }
installed_sha256() { sha256_of "$APP_BIN"; }

# The sha256 of the app binary inside a .deb, without installing it.
deb_binary_sha256() {
  local sum
  # Tauri names it usr/bin/...; dpkg-deb --build, which repacks the .deb with xz, names it ./usr/bin/...
  read -r sum _ < <(dpkg-deb --fsys-tarfile "$1" | tar -xO --wildcards '*usr/bin/euro-office-lite' | sha256sum)
  echo "$sum"
}

app_pids() { pgrep -x "$APP_PROC"; }
process_gone() { ! kill -0 "$1" 2>/dev/null; }

recover_entries() { find "$CONFIG_DIR/recover" -mindepth 1 -maxdepth 1 2>/dev/null; }

# --- display -----------------------------------------------------------------

display_ready() { x xdpyinfo >/dev/null 2>&1; }

# A window manager names itself on the root window of the display it manages.
has_window_manager() { x xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 'window id'; }

# Pids of the display processes this run started, for stop_display.
STARTED_XVFB=""
STARTED_OPENBOX=""

start_display() {
  if ! display_ready; then
    setsid nohup Xvfb "$HARNESS_DISPLAY" -screen 0 1600x1000x24 >/dev/null 2>&1 </dev/null &
    STARTED_XVFB=$!
    wait_for 10 display_ready || die "Xvfb did not start on $HARNESS_DISPLAY"
  fi
  # Asked of this display: an openbox of another display, or one that is
  # still ending with the display of the run before, manages no window here.
  has_window_manager && return 0
  DISPLAY=$HARNESS_DISPLAY setsid nohup openbox >/dev/null 2>&1 </dev/null &
  STARTED_OPENBOX=$!
  wait_for 10 has_window_manager || die "openbox did not start on $HARNESS_DISPLAY"
}

# Stops only what start_display started; a display that was already there stays.
stop_display() {
  [ -n "$STARTED_OPENBOX" ] && kill "$STARTED_OPENBOX" 2>/dev/null
  [ -n "$STARTED_XVFB" ] && kill "$STARTED_XVFB" 2>/dev/null
  return 0
}

screenshot() { x import -window root "$1" 2>/dev/null; }

# --- windows -------------------------------------------------------------------

windows_of() { x xdotool search --all --onlyvisible --pid "$1" 2>/dev/null; }

# window_geometry WINDOW: prints "X Y WIDTH HEIGHT".
window_geometry() {
  local WINDOW X Y WIDTH HEIGHT SCREEN
  eval "$(x xdotool getwindowgeometry --shell "$1" 2>/dev/null)"
  echo "${X:-0} ${Y:-0} ${WIDTH:-0} ${HEIGHT:-0}"
}

window_width() {
  local left top width height
  read -r left top width height < <(window_geometry "$1")
  echo "$width"
}

# The editor window of a process: its widest visible window.
main_window() {
  local w width best="" best_width=0
  for w in $(windows_of "$1"); do
    width=$(window_width "$w")
    [ "$width" -gt "$best_width" ] || continue
    best=$w
    best_width=$width
  done
  [ -n "$best" ] && echo "$best"
}

# The process's other titled windows, one "ID TITLE" per line: its dialogs.
dialogs_of() {
  local main w name
  main=$(main_window "$1")
  for w in $(windows_of "$1"); do
    [ "$w" = "$main" ] && continue
    name=$(x xdotool getwindowname "$w" 2>/dev/null)
    [ -n "$name" ] && echo "$w $name"
  done
}

has_dialog() { [ -n "$(dialogs_of "$1")" ]; }

# main_window_title PID: the title of the editor window of PID.
main_window_title() { x xdotool getwindowname "$(main_window "$1")" 2>/dev/null; }

# windows_report PID: the windows of PID in one line, for the detail of a case.
windows_report() {
  local w
  for w in $(windows_of "$1"); do
    printf '%s; ' "$(x xdotool getwindowname "$w" 2>/dev/null)"
  done
}

click_window_center() {
  local left top width height
  read -r left top width height < <(window_geometry "$1")
  x xdotool mousemove $(( left + width / 2 )) $(( top + height / 2 )) click 1
}

# --- app -----------------------------------------------------------------------

# find_new_pid " PID PID ": an app process that is not in the list.
find_new_pid() {
  local p
  for p in $(app_pids); do
    case $1 in *" $p "*) ;; *) echo "$p"; return 0 ;; esac
  done
  return 1
}

has_main_window() { [ -n "$(main_window "$1")" ]; }

# --- input ---------------------------------------------------------------------

# close_feature_tip PID: the presentation editor of a fresh profile shows a
# "New: GIF playback in slideshow mode" tip over the slide, which takes the
# click and the keys. Its Got it is pressed through the inspector: the runner
# has no accessibility bus to find it by its name.
close_feature_tip() {
  is_presentation_edit || return 0
  if press_in_page "press-tip.js Got+it"; then
    log "closed the tip with Got it"
    return 0
  fi
  log "no Got it tip in the window"
}

# focus_document PID [WINDOW]: brings the editor window up and clicks in its middle.
focus_document() {
  local w=${2:-}
  [ -n "$w" ] || w=$(main_window "$1") || return 1
  x xdotool windowactivate --sync "$w"
  sleep 0.5
  close_feature_tip "$1"
  click_window_center "$w"
  sleep 0.5
}

# focus_start_screen PID: brings the window of an app with no document up and
# clicks near its bottom left corner, where the start screen has nothing to
# press, so the page takes the keys.
focus_start_screen() {
  local w left top width height
  w=$(main_window "$1")
  x xdotool windowactivate --sync "$w"
  sleep 0.5
  read -r left top width height < <(window_geometry "$w")
  x xdotool mousemove $(( left + 30 )) $(( top + height - 30 )) click 1
  sleep 0.5
}

# send_keys KEYS: an xdotool key list, as the case files write it.
send_keys() {
  # shellcheck disable=SC2086 # a key list
  x xdotool key --delay 200 $1
}

send_text() { x xdotool type --delay 40 "$1"; }

# button_keys LABEL: the keys that press a button of the page from where the
# click in the middle of the window leaves the focus. The runner has no
# accessibility bus to find a button by its name.
button_keys() {
  case $1 in
    # The Markdown page opens in its preview: four Shift+Tab reach Edit.
    Edit) echo "shift+Tab shift+Tab shift+Tab shift+Tab space" ;;
    *) return 1 ;;
  esac
}

# press_button PID LABEL: presses the button LABEL of the focused window.
press_button() {
  local keys
  keys=$(button_keys "$2") || { log "no keys for the button $2"; return 1; }
  send_keys "$keys"
}

# send_keys_to PID KEYS: KEYS to the editor window of PID.
send_keys_to() {
  # shellcheck disable=SC2086 # a key list
  x xdotool windowactivate --sync "$(main_window "$1")" key $2
}

# type_save_path DIALOG PATH: the dialog offers the name of the document,
# selected or not: replace it with PATH and confirm.
type_save_path() {
  x xdotool windowactivate --sync "$1"
  sleep 1
  send_keys ctrl+a
  send_text "$2"
  # GTK may still be completing the typed path: the Return goes once the
  # entry has settled, and once more if the dialog is still up.
  sleep 1
  send_keys Return
  sleep 3
  window_shown "$1" || return 0
  log "the Save dialog is still up after Return: pressing it again"
  x xdotool windowactivate --sync "$1"
  send_keys Return
}

window_shown() { x xwininfo -id "$1" 2>/dev/null | grep -q 'Map State: IsViewable'; }

# type_open_path DIALOG PATH: Ctrl+L gives the GTK Open dialog its location
# field, which takes a whole path. The first Return may only close the list
# of completions under the field: a dialog that is still there gets another.
type_open_path() {
  x xdotool windowactivate --sync "$1"
  sleep 1
  send_keys ctrl+l
  send_keys ctrl+a
  send_text "$2"
  sleep 1
  send_keys Return
  sleep 2
  window_shown "$1" && send_keys Return
  return 0
}

# Extra environment of the next launch_app: run.sh fills it for a case that
# needs the inspector, and empties it for the others.
LAUNCH_ENV=()
# Options of the next launch_app before its file: run.sh fills it for a case
# that starts on a blank document (--new-document).
LAUNCH_ARGS=()

# inspector_env: the two variables that make WebKitGTK serve its remote
# inspector on the loopback interface. The app needs no change for it.
inspector_env() {
  echo "WEBKIT_INSPECTOR_SERVER=127.0.0.1:$HARNESS_INSPECT_SOCKET_PORT"
  echo "WEBKIT_INSPECTOR_HTTP_SERVER=127.0.0.1:$HARNESS_INSPECT_PORT"
}

# What gives the next launch_app its session bus: a bus of its own, or
# nothing when LAUNCH_ENV names the bus of the fake portal.
LAUNCH_BUS=(dbus-run-session --)

process_binary() { readlink "/proc/$1/exe"; }

check_running_binary() {
  [ "${HARNESS_MODE:-}" = release ] || return 0
  local actual
  actual=$(process_binary "$1") || return 1
  log "pid $1 executable: $actual"
  [ -n "$actual" ] && [ "$APP_BIN" -ef "$actual" ]
}

# launch_app FILE LOG: starts the app on FILE and prints its pid once it has a window.
# With an empty FILE the app starts on its start screen, with no document.
# Its own session bus: the desktop portal of a systemd user session without
# DISPLAY delays every GTK start by about 30 s.
launch_app() {
  local file=$1 out=$2 before pid="" i
  before=" $(app_pids | tr '\n' ' ') "
  (
    cd "$(dirname "$file")" || exit 1
    env -u WAYLAND_DISPLAY DISPLAY="$HARNESS_DISPLAY" GDK_BACKEND=x11 XDG_SESSION_TYPE=x11 \
      "${LAUNCH_ENV[@]}" \
      setsid nohup "${LAUNCH_BUS[@]}" "$APP_BIN" "${LAUNCH_ARGS[@]}" ${file:+"$file"} >"$out" 2>&1 </dev/null &
  )
  for (( i = 0; i < 120; i++ )); do
    pid=$(find_new_pid "$before") && break
    sleep 0.5
  done
  [ -n "$pid" ] || return 1
  wait_for 60 has_main_window "$pid" || return 1
  check_running_binary "$pid" || return 1
  echo "$pid"
}

# launch_second_app FILE LOG: one more process of the app on FILE, while
# another runs. Prints its pid.
launch_second_app() { launch_app "$1" "$2"; }

# launch_with BINARY FILE LOG: launch_app with another binary of the app.
launch_with() { APP_BIN=$1 launch_app "$2" "$3"; }

# end_process PID: ends a process whatever its window shows: SIGTERM, then SIGKILL.
end_process() {
  kill "$1" 2>/dev/null
  wait_for 10 process_gone "$1" && return 0
  kill -9 "$1" 2>/dev/null
  wait_for 5 process_gone "$1"
}

# open_state LOG: "failed" or "ready" once the app log says so. A .md opens
# in the Markdown page, which says neither: the backend's [OPEN] markdown
# lines stand for them.
open_state() {
  grep -q '\[OPEN\] failed' "$1" && { echo failed; return 0; }
  grep -q '\[OPEN\] markdown failed:' "$1" && { echo failed; return 0; }
  grep -q 'Document ready' "$1" && { echo ready; return 0; }
  grep -q '\[OPEN\] markdown success' "$1" && { echo ready; return 0; }
  return 1
}

# wait_open LOG SECONDS: prints failed, ready or timeout.
wait_open() {
  local i
  for (( i = 0; i < $2 * 2; i++ )); do
    open_state "$1" && return 0
    sleep 0.5
  done
  echo timeout
}

dismiss_dialogs() {
  local id name
  while read -r id name; do
    [ -n "$id" ] || continue
    x xdotool windowactivate --sync "$id" key Return
    sleep 1
  done < <(dialogs_of "$1")
}

# close_app PID [SECONDS]: prints closed, forced (SIGTERM) or killed (SIGKILL).
# SECONDS is how long the window gets to close by itself, 20 by default.
close_app() {
  local pid=$1 w
  w=$(main_window "$pid")
  [ -n "$w" ] && x wmctrl -i -c "$w"
  wait_for "${2:-20}" process_gone "$pid" && { echo closed; return 0; }
  kill "$pid" 2>/dev/null
  wait_for 10 process_gone "$pid" && { echo forced; return 0; }
  kill -9 "$pid" 2>/dev/null
  echo killed
}

# --- the fake desktop portal -----------------------------------------------------

# portal/: fake_portal.py and the config of the bus it runs on.
PORTAL_HOME=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/portal

# Set while a case has its fake portal: the address of its bus, the pids to
# stop and the log where the portal writes each call and each answer.
PORTAL_ADDRESS=""
PORTAL_BUS_PID=""
PORTAL_PID=""
PORTAL_LOG=""

portal_ready() { grep -q '^ready ' "$PORTAL_LOG" 2>/dev/null; }

# start_portal_bus: a session bus for one case, with no service started on
# demand (portal/bus.conf). dbus-daemon prints its address, then its pid.
start_portal_bus() {
  local started
  started=$(dbus-daemon --config-file="$PORTAL_HOME/bus.conf" --fork --print-address=1 --print-pid=1) || return 1
  PORTAL_ADDRESS=$(sed -n 1p <<< "$started")
  PORTAL_BUS_PID=$(sed -n 2p <<< "$started")
  [ -n "$PORTAL_ADDRESS" ] && [ -n "$PORTAL_BUS_PID" ]
}

# start_portal LOG ARGS...: the bus and the fake portal on it, answering as
# ARGS say (fake_portal.py). Fails when the portal does not own its name.
start_portal() {
  PORTAL_LOG=$1
  shift
  : > "$PORTAL_LOG"
  start_portal_bus || return 1
  DBUS_SESSION_BUS_ADDRESS=$PORTAL_ADDRESS setsid nohup python3 -I "$PORTAL_HOME/fake_portal.py" \
    "$PORTAL_LOG" "$@" >"$PORTAL_LOG.err" 2>&1 </dev/null &
  PORTAL_PID=$!
  wait_for 10 portal_ready
}

stop_portal() {
  [ -n "$PORTAL_PID" ] && kill "$PORTAL_PID" 2>/dev/null
  [ -n "$PORTAL_BUS_PID" ] && kill "$PORTAL_BUS_PID" 2>/dev/null
  PORTAL_PID=""
  PORTAL_BUS_PID=""
  PORTAL_ADDRESS=""
  return 0
}

# portal_env: the bus of the fake portal, and GTK told to take its file
# dialogs from the portal outside a Flatpak too (GtkFileChooserNative).
# GLib then takes the proxy and the network from the portal as well, as in a
# Flatpak: GLib 2.72 reads GTK_USE_PORTAL for that, GLib 2.76 and later
# GIO_USE_PORTALS.
portal_env() {
  echo "DBUS_SESSION_BUS_ADDRESS=$PORTAL_ADDRESS"
  echo "GTK_USE_PORTAL=1"
  echo "GIO_USE_PORTALS=1"
}

# --- JSON ----------------------------------------------------------------------

json_str() {
  local s
  s=$(printf '%s' "$1" | tr -d '\000-\010\013\014\016-\037')
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  s=${s//$'\n'/\\n}
  s=${s//$'\r'/\\r}
  s=${s//$'\t'/\\t}
  printf '"%s"' "$s"
}
