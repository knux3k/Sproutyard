#!/usr/bin/env bash
# Makes the page's folder from the web package: make.sh <package folder> <out folder>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); from=$1; out=$2
mkdir -p "$out"
cp "$from/engine_web.js" "$from/env.js" "$from/CREDITS.txt" "$from/licenses/THIRD-PARTY.txt" "$out/"
cp "$from/licenses/fonts-LICENSE.txt" "$out/FONTS.txt"
cp "$from/licenses/sproutyard-LICENSE-MIT" "$out/ENGINE-MIT.txt"; cp "$from/licenses/sproutyard-LICENSE-APACHE" "$out/ENGINE-APACHE.txt"
# No wasm-opt: it saves a quarter of the file, but nothing once the server compresses it.
cp "$from/engine_web_bg.wasm" "$out/"
printf '["%s"]' "$(base64 -w0 "$from/game.pack")" > "$out/pack.json"
sed -e "s#/\*WASM\*/0#$(wc -c <"$out/engine_web_bg.wasm")#" -e "s#/\*PACK\*/0#$(wc -c <"$out/pack.json")#" "$here/index.html" > "$out/index.html"
