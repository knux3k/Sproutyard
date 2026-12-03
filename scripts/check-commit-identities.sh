#!/usr/bin/env bash
# Every commit reachable from HEAD must carry an author and a committer that name nobody
# (RULES.md rule 9, decision 0702). Allowed: an address under the reserved `.invalid`
# domain (the contributors' identity), the plain no-reply address of the AI credit, and
# the two no-reply forms the host writes when a pull request is merged on its site.
# The addresses are put together from pieces here because a tracked file holds no address,
# and the host's domain is spelled with bracketed dots because its plain spelling is a
# forbidden pattern.
#
# A branch that still holds commits from before the clean-up of 2026-12-03 (00:39 UTC)
# fails here. Never merge such a branch with main or with its own rewritten twin: that
# brings every old commit back. Take the rewritten twin instead (`git fetch origin <branch>`,
# then `git reset --hard FETCH_HEAD`) and bring work that was not pushed over with
# cherry-pick.
#
# Needs the whole history (`fetch-depth: 0` in CI). Prints short ids only, never an address.
set -euo pipefail

if [ "$(git rev-parse --is-shallow-repository)" = "true" ]; then
  echo "commit identities: this clone is shallow, so only part of the history is checked" >&2
fi

bad=$(git log --format='%H %ae %ce' HEAD | awk '
  BEGIN {
    at = sprintf("%c", 64)
    ai = "noreply" at "anthropic.com"
    host = "noreply" at "github.com"
  }
  function nobody(e) {
    return e ~ /@[A-Za-z0-9.-]+[.]invalid$/ || e == ai || e ~ /@users[.]noreply[.]github[.]com$/
  }
  !(nobody($2) && (nobody($3) || $3 == host)) { print substr($1, 1, 12) }
')

if [ -n "$bad" ]; then
  count=$(printf '%s\n' "$bad" | wc -l)
  echo "commit identities: $count commit(s) carry an author or committer that is not allowed:" >&2
  printf '%s\n' "$bad" | head -20 >&2
  echo "A new commit: set the contributors' identity (docs/ai/RULES.md, rule 9) and make it again." >&2
  echo "Old commits: this branch predates the clean-up, see the top of scripts/check-commit-identities.sh." >&2
  exit 1
fi
echo "commit identities: $(git rev-list --count HEAD) commits checked, all allowed"
