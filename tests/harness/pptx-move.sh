# Linux only. Sourced by run.sh for the five-slide fixture.
slide_probe() {
  probe_expression "$HERE/probes/$(case_value probe)" "$1" |
    python3 -I "$HERE/evaluate.py" --bounded "$HARNESS_INSPECT" "$HARNESS_INSPECT_PORT" /dev/stdin
}

slide_model() {
  local state
  state=$(slide_probe model) || return 1
  [[ $state =~ ^[ABCDE]{5}\ comment=(B|invalid|missing)\ shape=([ABCDE]|invalid)\ text=([ABCDE]|invalid)$ ]] || return 1
  echo "$state"
}

# Use ordinary mouse events for both the first-run tip and the drag.
slide_drag() {
  local pid=$1 window=$2 points left top width height xpos start end i
  OBSERVED=thumbnail-geometry-unavailable
  read -r left top width height < <(window_geometry "$window")
  points=$(slide_probe points) || return 1
  if [[ $points =~ ^tip\ ([0-9]+)\ ([0-9]+)$ ]]; then
    xpos=${BASH_REMATCH[1]}
    start=${BASH_REMATCH[2]}
    (( xpos < width && start < height )) || return 1
    pptx_focused "$pid" "$window" || { OBSERVED=edit-focus-lost; return 1; }
    x xdotool mousemove --window "$window" "$xpos" "$start" click 1 || return 1
    sleep 1
    points=$(slide_probe points) || return 1
  fi
  [[ $points =~ ^drag\ ([0-9]+)\ ([0-9]+)\ ([0-9]+)$ ]] || return 1
  xpos=${BASH_REMATCH[1]}
  start=${BASH_REMATCH[2]}
  end=${BASH_REMATCH[3]}
  (( xpos < width && start < end && end < height - 10 )) || return 1
  OBSERVED=edit-focus-lost
  pptx_focused "$pid" "$window" || return 1
  note "focused pid=$pid window=$window $points"
  OBSERVED=thumbnail-drag-failed
  x xdotool mousemove --window "$window" "$xpos" "$start" sleep 0.1 mousedown 1 || return 1
  for (( i = 1; i <= 9; i++ )); do
    if ! x xdotool sleep 0.05 mousemove --window "$window" "$xpos" "$(( start + (end - start) * i / 9 ))"; then
      x xdotool mouseup 1
      return 1
    fi
  done
  x xdotool sleep 0.1 mouseup 1 || return 1
  sleep 1
}

slide_move_save() {
  local pid=$1 doc=$2 source=$3 before=$4 log_file=$5 dir window initial moved reopened disk
  local original="ABCDE comment=B shape=B text=B" disk_status=0
  dir=$(dirname "$doc")
  OBSERVED=slide-input-invalid
  python3 -I "$HERE/pptx_move.py" "$doc" "$original" >/dev/null || return 1
  OBSERVED=edit-focus-lost
  window=$(main_window "$pid") && pptx_focused "$pid" "$window" || return 1
  OBSERVED=slide-input-probe-failed
  initial=$(slide_model) || return 1
  note "original=$initial"
  [ "$initial" = "$original" ] || return 1
  slide_drag "$pid" "$window" || return 1
  OBSERVED=slide-move-probe-failed
  moved=$(slide_model) || return 1
  note "moved=$moved"
  OBSERVED=slide-order-unchanged-or-wrong
  [[ $moved = "ACBDE "* ]] || return 1
  OBSERVED=slide-screenshot-unavailable
  screenshot "$dir/moved.png" || return 1

  # Even a bad move must reach disk so the control proves both losses on reopen.
  save_document "$pid" "$doc" "$before" "$log_file" strict "$window" || return 1
  profile_saved_hash=$(sha256_of "$doc")
  note "saved=$profile_saved_hash"
  OBSERVED=slide-close-failed
  layout_owns_pid "$pid" "$profile" || return 1
  layout_first_closed=true
  [ "$(close_app "$pid")" = closed ] || return 1
  OBSERVED=slide-file-changed
  [ "$(sha256_of "$source")" = "$before" ] || return 1
  [ "$(sha256_of "$doc")" = "$profile_saved_hash" ] || return 1
  disk=$(python3 -I "$HERE/pptx_move.py" "$doc" "$moved") || disk_status=$?
  note "disk=$disk"

  OBSERVED=slide-reopen-failed
  RESTARTED_PID=$(launch_layout "$doc" "$dir/reopen.log" "$profile") || return 1
  [ "$(wait_open "$dir/reopen.log" 120)" = ready ] || return 1
  sleep 3
  OBSERVED=reopen-focus-lost
  window=$(main_window "$RESTARTED_PID") && pptx_focused "$RESTARTED_PID" "$window" || return 1
  OBSERVED=slide-reopen-probe-failed
  reopened=$(slide_model) || return 1
  note "reopened pid=$RESTARTED_PID $reopened"
  OBSERVED=slide-integrity-mismatch
  [ "$disk_status" = 0 ] && [ "$disk" = "$reopened" ] || return 1
  case $disk in
    "ACBDE comment=B shape=B text=B") OBSERVED=slide-integrity-preserved ;;
    "ACBDE comment=missing shape=C text=C") OBSERVED=comment-lost-links-redirected ;;
  esac
}
