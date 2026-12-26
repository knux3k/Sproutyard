#!/bin/sh
# Fetches the one OpenVR SDK header the driver needs (BSD-3-Clause), pinned by tag and SHA-256,
# into third_party/openvr (not committed). A header already there with the pinned sum is kept,
# so a cache (CI keeps third_party/ between runs) or an earlier fetch needs no network.
# Downloads retry: raw.githubusercontent.com answers 503 now and then.
set -eu
TAG=v2.18.4
SUM=58b08c7e8e6836605c2bdb2b02459d43b6fe5d9db0c8664ae78d697e8d17a17e
cd "$(dirname "$0")"
dir=third_party/openvr
pinned() {
  [ -f "$dir/openvr_driver.h" ] && [ -f "$dir/LICENSE" ] &&
    echo "$SUM  $dir/openvr_driver.h" | sha256sum -c - >/dev/null 2>&1
}
if pinned; then
  echo "$dir/openvr_driver.h: OK (kept)"
  exit 0
fi
mkdir -p "$dir"
base=https://raw.githubusercontent.com/ValveSoftware/openvr/$TAG
# curl's --retry covers 5xx, 408 and 429 and dropped connections; the loop covers the rest.
get() {
  n=1
  while :; do
    curl -sSfL --retry 4 --retry-delay 3 --connect-timeout 20 --max-time 120 "$base/$1" -o "$2.part" &&
      mv "$2.part" "$2" && return 0
    rm -f "$2.part"
    [ "$n" -ge 3 ] && return 1
    echo "fetch $1 failed (try $n of 3), waiting $((n * 10)) s"
    sleep $((n * 10))
    n=$((n + 1))
  done
}
get headers/openvr_driver.h "$dir/openvr_driver.h"
get LICENSE "$dir/LICENSE"
echo "$SUM  $dir/openvr_driver.h" | sha256sum -c -
