#!/bin/sh
# Builds the stand-in driver and runs it in the fake vrserver against the real player
# (decision 0910). Needs cmake, a C++17 compiler, python3 and a built `sproutyard`
# (SPROUTYARD=path, default target/debug/sproutyard). Linux, or Git Bash on Windows.
# OFF_ONLY=1 stops after the two "off" checks (no player needed).
# SANITIZE=1 builds with AddressSanitizer and UndefinedBehaviorSanitizer (Linux).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
sy=${SPROUTYARD:-$repo/target/debug/sproutyard}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
"$here/fetch-openvr.sh"
san=""
if [ "${SANITIZE:-0}" = 1 ]; then
  san="-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer"
fi
cmake -S "$here" -B "$work/build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_CXX_FLAGS="$san" \
  -DCMAKE_EXE_LINKER_FLAGS="$san" -DCMAKE_SHARED_LINKER_FLAGS="$san" >/dev/null
cmake --build "$work/build" --config Release -j 4 >/dev/null
host=$(find "$work/build" -name 'standin_host*' -type f \( -name '*.exe' -o -perm -u+x \) | head -n 1)
driver=$(find "$work/build/sproutyard_standin/bin" -type f -name 'driver_sproutyard_standin.*' | head -n 1)
export SPROUTYARD_STANDIN_MARKER="$work/marker.txt"

echo "1. no marker: the driver stays off"
"$host" "$driver" off

echo "2. a stale marker: still off"
printf 'sproutyard-standin 1\nport 47611\npid 1\n' > "$SPROUTYARD_STANDIN_MARKER"
touch -d '1 minute ago' "$SPROUTYARD_STANDIN_MARKER" 2>/dev/null || touch -t "$(date -d '1 minute ago' +%Y%m%d%H%M.%S)" "$SPROUTYARD_STANDIN_MARKER"
"$host" "$driver" off
rm -f "$SPROUTYARD_STANDIN_MARKER"
if [ "${OFF_ONLY:-0}" = 1 ]; then
  echo "stand-in driver: built, and off without the player"
  exit 0
fi

echo "3. the player drives the driver; then stops, and the devices go away"
"$sy" standin "$here/test/e2e.input.json" --hold 0.5 --wait 20 --port 47611 > "$work/player.json" &
player=$!
sleep 1
"$host" "$driver" on 5 > "$work/host.json"
wait "$player"
python3 -I "$here/test/check.py" "$work/host.json" "$work/player.json"
test ! -e "$SPROUTYARD_STANDIN_MARKER" || { echo "marker left behind"; exit 1; }
echo "stand-in driver: all checks passed"
