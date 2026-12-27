#!/usr/bin/env bash
set -euo pipefail

out="$1"
shift
mkdir -p "$out"
export ROALT_DATA_DIR
ROALT_DATA_DIR="$(mktemp -d)"
log="$ROALT_DATA_DIR/logs/roalt.log"

"$@" >"$out/stdout.txt" 2>&1 &
trap 'pkill -f roalt || true' EXIT

wait_for() {
  for _ in $(seq 1 "$2"); do
    grep -q "$1" "$log" 2>/dev/null && return
    xdotool mousemove $((RANDOM % 600 + 200)) $((RANDOM % 400 + 100)) click 1 || true
    sleep 1
  done
  echo "::error::RoALT's log never said \"$1\""
  tail -n 60 "$log"
  ps -eo pid,ppid,stat,args | grep -i webkit | cut -c1-160
  import -window root "$out/never.png" || true
  return 1
}

wait_for "main window shown" 30
sleep 5
stuck=$(pgrep WebKitWebProces)
kill -STOP $stuck
wait_for "hasn't answered for" 40
sleep 8
page=$(pgrep -n WebKitWebProces)
import -window root "$out/after-reload.png" || true
cp "$log" "$out/roalt.log"
if grep -qx "$page" <<<"$stuck"; then
  echo "::error::the stuck page is still there"
  exit 1
fi
echo "page process" $stuck "was replaced by $page"
