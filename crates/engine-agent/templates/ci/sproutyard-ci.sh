#!/usr/bin/env bash
# Written by `sproutyard op project_ci` (engine decision 0617): the game checks of
# .github/workflows/sproutyard.yml. Run them on your own machine the same way:
#   SPROUTYARD=sproutyard bash .github/sproutyard-ci.sh
# SPROUTYARD is the command that runs the engine (default `sproutyard`); it may hold
# several words, such as `cargo run -q --release --locked --` for a game with its own binary.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 2
read -r -a M <<< "${SPROUTYARD:-sproutyard}"
failed=0

echo "== project_validate"
out=$("${M[@]}" --json op project_validate)
code=$?
if [ "$code" -ne 0 ] || printf '%s' "$out" | grep -q '"ok":false'; then
    printf '%s\n' "$out"
    echo "FAILED: project_validate (fix the diagnostics above and run again; a long list shows its first page)"
    failed=1
else
    echo "ok"
fi

if ls tests/*.test.json > /dev/null 2>&1; then
    echo "== test_run"
    out=$("${M[@]}" --json op test_run)
    code=$?
    if [ "$code" -ne 0 ] || ! printf '%s' "$out" | grep -q '"failed":0[,}]'; then
        printf '%s\n' "$out"
        echo "FAILED: test_run (each failed assertion is listed above)"
        failed=1
    else
        echo "ok"
    fi
else
    echo "== test_run: no tests/*.test.json, skipped"
fi

if [ -f stability/suite.json ]; then
    echo "== stability (fast)"
    if ! "${M[@]}" stability --out target/sproutyard-stability; then
        echo "FAILED: stability (reports and replay files in target/sproutyard-stability)"
        failed=1
    fi
else
    echo "== stability: no stability/suite.json, skipped"
fi

exit "$failed"
