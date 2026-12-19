#!/bin/bash
# One Linux GUI action. The parent checks every exit status and the files on disk.
if [ "$1" = supervise ]; then
  status=$2
  shift 2
  "$@"
  code=$?
  echo "$code" > "$status"
  exit "$code"
fi

. "$(dirname "$0")/run.sh"
action=$1
doc=$2
pid=$3
token=$4
dir=$(dirname "$doc")
OUT=$dir
CASE=([input]="$(basename "$doc")" [dialog_match]="Save")
case ${doc##*.} in
  docx|pptx) CASE[keys_before]=ctrl+End; CASE[type]=" Edit$token" ;;
  xlsx) CASE[keys_before]=ctrl+Home; CASE[type]=47; CASE[keys_after]=Return ;;
  *) die "unsupported document" ;;
esac

case $action in
  open|reopen)
    [ -z "$(app_pids)" ] || die "app already running"
    mapfile -t LAUNCH_ENV < <(inspector_env)
    LAUNCH_BUS=(bash "$HERE/journey.sh" supervise "$dir/$action.status" dbus-run-session --)
    pid=$(launch_app "$doc" "$dir/$action.log") || die "launch failed"
    echo "$pid" > "$dir/$action.pid"
    [ "$(wait_open "$dir/$action.log" 120)" = ready ] || die "document did not open"
    sleep 5
    ;;
  edit) edit_document "$pid" ;;
  title)
    [ -f "$HERE/probes/journey.js" ] || die "missing title probe"
    probe_expression "$HERE/probes/journey.js" pptx | evaluate_js /dev/stdin 2>/dev/null ||
      die "title inspector unavailable"
    ;;
  save)
    if [[ $doc == *.pptx ]]; then
      if ! save_document "$pid" "$doc" "$token" "$dir/open.log" strict; then
        log "$OBSERVED"
        case $OBSERVED in
          save-key-failed) exit 4 ;;
          save-not-written) exit 5 ;;
          *) exit 2 ;;
        esac
      fi
    else
      save_document "$pid" "$doc" "$token" "$dir/open.log" || die "$OBSERVED $DETAIL"
    fi
    ;;
  read)
    # Python validates the title probe before requesting a PPTX screenshot.
    if [[ $doc != *.pptx ]]; then
      spec="journey.js ${doc##*.}"
      if [[ $doc == *.docx ]]; then spec=word-text.js; fi
      write_probe "$spec" "$dir/probe.js" || die "missing probe"
      evaluate_js "$dir/probe.js" > "$dir/state.txt" || die "inspector unavailable"
    fi
    send_keys_to "$pid" Escape
    sleep 1
    window=$(main_window "$pid") || die "missing editor window"
    [ "$(x xdotool getwindowpid "$window")" = "$pid" ] || die "wrong editor window"
    x import -window "$window" "$dir/reopened.png" || die "no screenshot"
    echo "$pid $window" > "$dir/window.txt"
    ;;
  export)
    [ ! -e "$dir/export.pdf" ] || die "PDF already exists"
    save_as_named "$pid" "$dir/export.pdf" "$dir/reopen.log" || die "$OBSERVED $DETAIL"
    ;;
  close)
    window=$(main_window "$pid") || die "no window to close"
    x wmctrl -i -c "$window" || die "close request failed"
    if ! wait_for 20 process_gone "$pid"; then
      end_process "$pid"
      if [[ $doc == *.pptx ]]; then
        log "forced close"
        wait_for 5 has_content "$dir/$token.status"
        exit 3
      fi
      die "forced close"
    fi
    wait_for 5 has_content "$dir/$token.status" || die "missing exit status"
    ;;
  *) die "unknown action" ;;
esac
