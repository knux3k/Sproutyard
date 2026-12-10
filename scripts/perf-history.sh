#!/usr/bin/env bash
# Performance history on main (TLS-11, decision 0645; docs/ai/PERFORMANCE.md, "History").
# Runs the shared suite without the GPU cases, adds the report to the history kept on the
# `perf-history` branch (one file, outside main's tree), prints what moved into the job
# summary, and pushes the history back. Needs `sproutyard` built in release (the job did).
# With PERF_HISTORY_PUSH unset it changes nothing outside the working folder.
set -euo pipefail

BIN=${SPROUTYARD_BIN:-target/release/sproutyard}
HIST=.sproutyard/perf/history.json
RUN=.sproutyard/perf/run.json
BRANCH=perf-history
COMMIT=${GITHUB_SHA:-$(git rev-parse HEAD)}
mkdir -p .sproutyard/perf

# The history so far, if the branch exists.
if git fetch --quiet --depth=1 origin "$BRANCH" 2>/dev/null; then
  git show FETCH_HEAD:history.json >"$HIST"
else
  rm -f "$HIST"
fi

# Sim and startup cases only: the render cases take over ten minutes on a software GPU and
# say nothing about a real one (their counts are held by `perf_proofs`).
"$BIN" op perf_suite '{"label":"main","out":"'"$RUN"'","no_gpu":true,"max_busy_pct":100}' >/dev/null
"$BIN" op perf_history '{"history":"'"$HIST"'","report":"'"$RUN"'","commit":"'"$COMMIT"'"}' >.sproutyard/perf/answer.json

summary=${GITHUB_STEP_SUMMARY:-/dev/stdout}
{
  echo "### Performance history"
  jq -r '.result | "Class `\(.class)`, \(.points[0]) points of \(.points[1]). \(if (.noise_pct | length) > 0 then "Noise of times (median, p90, max): " + (.noise_pct | map(tostring + " %") | join(", ")) + "." else .note end)"' .sproutyard/perf/answer.json
  for kind in moved drift; do
    n=$(jq ".result.$kind | length" .sproutyard/perf/answer.json)
    if [ "$n" -gt 0 ]; then
      echo; echo "**$kind**"; echo
      echo "| case | metric | before | after | change | noise | commits |"
      echo "| --- | --- | --- | --- | --- | --- | --- |"
      jq -r ".result.$kind[] | \"| \(.case) | \(.metric) | \(.before) | \(.after) | \(.change_pct) % | \(.noise_pct) % | \`\(.commits)\` |\"" .sproutyard/perf/answer.json
    fi
  done
  if [ "$(jq '(.result.moved | length) + (.result.drift | length)' .sproutyard/perf/answer.json)" = 0 ]; then
    echo; echo "Nothing moved beyond the noise."
  fi
} >>"$summary"

# The contributors' identity (RULES.md rule 9), an address under the reserved `.invalid`;
# the at sign is built here as scripts/check-commit-identities.sh does, so no address is
# written in a tracked file.
ident_mail="contributors$(printf '\100')history.invalid"

# Keep the history: one orphan branch, one file, one commit replaced each time.
if [ -n "${PERF_HISTORY_PUSH:-}" ]; then
  dir=$(mktemp -d)
  git worktree add --quiet --detach "$dir"
  (
    cd "$dir"
    git checkout --quiet --orphan "$BRANCH-$$"
    git rm -rf --quiet . >/dev/null 2>&1 || true
    cp "$OLDPWD/$HIST" history.json
    git add history.json
    git -c user.name="Marionette Contributors" -c user.email="$ident_mail" \
      commit --quiet -m "Performance history up to $COMMIT" -m "Co-Authored-By: Claude"
    git push --quiet --force origin "HEAD:refs/heads/$BRANCH"
  )
  git worktree remove --force "$dir"
  git branch --quiet -D "$BRANCH-$$"
fi
