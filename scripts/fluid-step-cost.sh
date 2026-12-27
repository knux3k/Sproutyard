#!/usr/bin/env bash
# Counts the instructions of 100 ticks of a small pond with fine tiles (decision 0963) and
# fails above LIMIT. Unlike a time, the count is the same from run to run, so a few percent
# lost in the step's inner loop show. Needs valgrind and the pinned toolchain.
#   scripts/fluid-step-cost.sh
# A change that earns its cost raises LIMIT: set it 2 % above the count printed here.
set -euo pipefail
LIMIT=1710000000
cd "$(dirname "$0")/.."

bin=$(cargo test --release --locked -p engine-fluid --test step_cost --no-run --message-format=json |
  jq -r 'select(.reason == "compiler-artifact" and .target.name == "step_cost") | .executable // empty')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
valgrind --tool=callgrind --callgrind-out-file="$work/out" "$bin" --ignored 2>&1 | tee "$work/log" | grep "test result"
grep -q "1 passed" "$work/log"
count=$(sed -n 's/.*Collected : \([0-9]*\).*/\1/p' "$work/log")
echo "fluid step cost: ${count:?no count from valgrind} instructions, limit $LIMIT"
if [ "$count" -gt "$LIMIT" ]; then
  echo "Over the limit: compare callgrind_annotate of this and the last good commit." >&2
  exit 1
fi
