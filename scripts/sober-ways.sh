#!/usr/bin/env bash
set -uo pipefail

out="$1"
mkdir -p "$out"
wait_for_network='until [ "$(wc -l </proc/net/route)" -gt 1 ]; do sleep 0.1; done; exec "$0" "$@"'

look() {
  local way="$1"
  shift
  export HOME
  HOME="$(mktemp -d)"
  "$@" >"$out/$way.txt" 2>&1 &
  local pid=$!
  if [ "$way" = around ]; then
    sleep 1
    pasta --config-net --quiet --foreground --netns "/proc/$pid/ns/net" --userns "/proc/$pid/ns/user" &
  elif [ "$way" = inside ]; then
    sleep 3
  fi
  for second in 10 30 60; do
    sleep $((second == 10 ? 10 : second == 30 ? 20 : 30))
    import -window root "$out/$way-$second.png"
  done
  flatpak kill org.vinegarhq.Sober || true
  sleep 3
  echo "== $way"
  tail -n 40 "$out/$way.txt"
}

export FLATPAK_USER_DIR="${FLATPAK_USER_DIR:-$HOME/.local/share/flatpak}"
sober=(flatpak run --user --socket=x11 --nosocket=wayland --env=SDL_VIDEODRIVER=x11)
look normal "${sober[@]}" org.vinegarhq.Sober
look inside "${sober[@]}" --unshare=network org.vinegarhq.Sober
look around unshare --user --map-current-user --net -- sh -c "$wait_for_network" "${sober[@]}" org.vinegarhq.Sober
