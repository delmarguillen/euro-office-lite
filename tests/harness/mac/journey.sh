#!/bin/bash
# One bounded action on the already launched Mac editor. No desktop screenshots.
. "$(dirname "$0")/lib.sh"
action=$1
doc=$2
pid=$3
token=$4
dir=$(dirname "$doc")

if [ "$action" = free ]; then
  [ -z "$(app_pids)" ] || exit 9
  exit 0
fi
[ "$(app_pids)" = "$pid" ] && check_running_binary "$pid" || exit 9

# Override activation only here. Never start another instance by app name.
activate_app() {
  osascript -e 'tell application "System Events"' \
    -e "set frontmost of (first application process whose unix id is $pid) to true" \
    -e 'end tell' >/dev/null || {
      echo "activate pid=$pid"
      exit 3
    }
}

# Check the frontmost process in the same AppleScript as each keystroke.
emit() {
  osascript -e 'on run argv' -e 'tell application "System Events"' \
    -e "if (unix id of (first application process whose frontmost is true)) is not $pid then error \"lost focus\"" \
    -e "$1" -e 'end tell' -e 'end run' "${2:-unused}" >/dev/null || exit 4
}

key() {
  local statement
  statement=$(chord_statements "$1") || exit 4
  emit "$statement"
  sleep 0.2
}

type_literal() { emit 'keystroke (item 1 of argv)' "$1"; }

# Never emit AX titles or dialog text on stdout.
editor_window() {
  local lines line id status=0 windows=0 sheets=0 others=0 match=no
  lines=$(window_lines "$pid") || status=$?
  if [ "$status" = 0 ] && [[ $lines == AXStandardWindow$'\t'*"${doc##*/}"* && $lines != *$'\n'* ]]; then
    return 0
  fi
  while IFS= read -r line; do
    case "$line" in
      AXSheet$'\t'*) sheets=$((sheets + 1)) ;;
      AXStandardWindow$'\t'*)
        windows=$((windows + 1))
        if [[ $line == *"${doc##*/}"* ]]; then match=yes; fi
        ;;
      ?*) others=$((others + 1)) ;;
    esac
  done <<< "$lines"
  id=$(window_id 2>/dev/null) || id=unknown
  [[ $id =~ ^[1-9][0-9]*$ ]] || id=unknown
  echo "$1 ax=$status pid=$pid windows=$windows sheets=$sheets other=$others match=$match id=$id"
  return 1
}

ready() {
  local file
  kill -0 "$pid" 2>/dev/null || exit 9
  for file in "$LOG_DIR"/js-debug-*-"$pid".log; do
    [ -f "$file" ] || continue
    case $(open_state "$file") in
      failed) exit 5 ;;
      ready) return 0 ;;
    esac
  done
  return 1
}

window_id() { osascript -l JavaScript "$MAC_DIR/journey-window.js" "$pid" window; }

capture() {
  local id image=$dir/$1 record=$dir/$2
  editor_window before-capture || exit 3
  id=$(window_id) || exit 6
  [[ $id =~ ^[1-9][0-9]*$ ]] && [ ! -e "$image" ] || exit 6
  screencapture -x -o -l "$id" -t png "$image" || exit 6
  [ -s "$image" ] && [ "$(window_id)" = "$id" ] && editor_window after-capture || exit 6
  printf '%s %s\n' "$pid" "$id" > "$record" || exit 6
}

save_panel() {
  local dialogs
  dialogs=$(dialogs_of "$pid")
  [[ $dialogs == "$pid-"*"Save"* && $dialogs != *$'\n'* ]]
}

if [ "$action" = ready ]; then
  wait_for 120 ready || exit 5
  sleep 5
fi
activate_app
sleep 0.4
editor_window initial || exit 3
case $action in
  ready) ;;
  edit)
    [[ $token =~ ^[0-9a-f]{8}$ ]] || exit 4
    if [[ $doc == *.pptx ]]; then
      close_feature_tip "$pid"
      editor_window after-tip || exit 3
      point=$(osascript -l JavaScript "$MAC_DIR/journey-window.js" "$pid" title) || exit 10
      [[ $point =~ ^-?[0-9]+\ -?[0-9]+$ ]] || exit 10
    else
      point=$(osascript "$MAC_DIR/center.applescript" "$pid") || exit 10
    fi
    emit 'return true'
    if [[ $doc == *.pptx ]]; then
      osascript -l JavaScript "$MAC_DIR/click.js" $point "$pid" canvas >/dev/null || exit 10
    else
      osascript -l JavaScript "$MAC_DIR/click.js" $point "$pid" >/dev/null || exit 10
    fi
    sleep 0.5
    if [[ $doc == *.xlsx ]]; then
      key ctrl+Home
      type_literal 47
      key Return
    else
      key ctrl+End
      type_literal " Edit$token"
    fi
    sleep 1
    if [[ $doc == *.pptx ]]; then capture edited.png edited-window.txt; fi
    ;;
  save) key ctrl+s ;;
  read)
    if [[ $doc == *.pptx ]]; then
      # The first edit handled the one-time tip. Capture the reopened slide
      # as displayed, without scanning the entire AX tree or sending a key.
      emit 'return true'
    else
      key Escape
    fi
    sleep 1
    capture reopened.png window.txt
    ;;
  export)
    [ ! -e "$dir/export.pdf" ] || exit 11
    key ctrl+shift+s
    sleep 1
    key Return
    wait_for 20 save_panel || exit 7
    key super+shift+g
    sleep 1
    type_literal "$dir"
    key Return
    sleep 1
    save_panel && set_save_name "$pid" export.pdf || exit 8
    sleep 0.5
    [ ! -e "$dir/export.pdf" ] || exit 11
    save_panel || exit 7
    key Return
    ;;
  close) key super+q ;;
  *) exit 2 ;;
esac
