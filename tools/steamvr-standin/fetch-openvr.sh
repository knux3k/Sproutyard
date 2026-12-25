#!/bin/sh
# Fetches the one OpenVR SDK header the driver needs (BSD-3-Clause), pinned by tag and SHA-256,
# into third_party/openvr (not committed).
set -eu
TAG=v2.18.4
SUM=58b08c7e8e6836605c2bdb2b02459d43b6fe5d9db0c8664ae78d697e8d17a17e
cd "$(dirname "$0")"
mkdir -p third_party/openvr
base=https://raw.githubusercontent.com/ValveSoftware/openvr/$TAG
curl -sSfL "$base/headers/openvr_driver.h" -o third_party/openvr/openvr_driver.h
curl -sSfL "$base/LICENSE" -o third_party/openvr/LICENSE
echo "$SUM  third_party/openvr/openvr_driver.h" | sha256sum -c -
