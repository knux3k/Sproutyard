#!/usr/bin/env bash
# The web build (PLT-2, decision 0588): the engine's simulation as WebAssembly with its
# JavaScript glue, in target/web/pkg. Needs the wasm32-unknown-unknown target, clang (QuickJS
# is C) and wasm-bindgen-cli at the version Cargo.lock pins for wasm-bindgen.
# Then: SPROUTYARD_WEB_PKG=target/web/pkg cargo test -p engine-web --test browser
set -euo pipefail

want=$(awk '/^name = "wasm-bindgen"$/{getline; gsub(/version = |"/,""); print; exit}' Cargo.lock)
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')
if [ "$have" != "$want" ]; then
  echo "wasm-bindgen-cli $want is needed (found: ${have:-none}): cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi
cargo build --locked -p engine-web --target wasm32-unknown-unknown --profile web
mkdir -p target/web/pkg
wasm-bindgen --target web --remove-name-section --remove-producers-section --out-dir target/web/pkg target/wasm32-unknown-unknown/web/engine_web.wasm
cp crates/engine-web/web/*.js crates/engine-web/web/*.html target/web/pkg/
raw=$(wc -c <target/web/pkg/engine_web_bg.wasm)
zipped=$(gzip -9 -c target/web/pkg/engine_web_bg.wasm | wc -c)
echo "engine_web_bg.wasm: $raw bytes, $zipped gzipped"
