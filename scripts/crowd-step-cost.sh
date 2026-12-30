#!/usr/bin/env bash
# Counts the instructions of 120 ticks of a crowd of 2,000 rows on flat ground and on a round
# world (decision 0954) and fails above a limit. The share of one time in the other changed with
# the machine that ran them; the counts do not. Needs valgrind and the pinned toolchain.
#   scripts/crowd-step-cost.sh
# A change that earns its cost raises a limit: set it 2 % above the count printed here.
set -euo pipefail
FLAT_LIMIT=1139000000
ROUND_LIMIT=1300000000
cd "$(dirname "$0")/.."

bin=$(cargo test --release --locked -p engine-nav --test step_cost --no-run --message-format=json |
  jq -r 'select(.reason == "compiler-artifact" and .target.name == "step_cost") | .executable // empty')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# count <test> <limit>: only the ticks inside `counted_steps`, not the loading before them.
count() {
  valgrind --tool=callgrind --callgrind-out-file="$work/out" --toggle-collect='*counted_steps*' \
    "$bin" --ignored --exact "$1" 2>&1 | tee "$work/log" | grep "test result"
  grep -q "1 passed" "$work/log"
  local n
  n=$(sed -n 's/.*Collected : \([0-9]*\).*/\1/p' "$work/log")
  echo "$1: ${n:?no count from valgrind} instructions, limit $2"
  # Nothing counted means the function's name was not found, not that it got cheap.
  if [ "$n" -gt "$2" ] || [ "$n" -lt $(($2 / 2)) ]; then
    echo "Outside the limit: compare callgrind_annotate of this and the last good commit." >&2
    return 1
  fi
}

failed=0
count a_crowd_crosses_flat_ground "$FLAT_LIMIT" || failed=1
count a_crowd_crosses_a_corner_of_a_round_world "$ROUND_LIMIT" || failed=1
exit "$failed"
