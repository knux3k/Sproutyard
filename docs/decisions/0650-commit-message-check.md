# 0650: Commit messages are checked

Date: 2026-12-02. Status: accepted. Focuses 2 (limited context), 3 (performance).

## Context

RULES.md rule 9 wants commit messages without names, addresses or links, and the AI credit as
a plain trailer. The hygiene test reads files only, so on the first day of parallel packages
26 of 61 commits that reached main carried a session link, a model name or an address. A
message cannot be corrected once it is on main without rewriting history.

## Options

1. A GitHub check on the pull request title and body only: misses the commits.
2. A test over the branch's commits, plus a local hook running the same code.
3. A hook alone: nothing forces anyone to turn it on.

## Decision

Option 2. `crates/marionette-cli/tests/commit_messages.rs` holds one check, used twice. It
fails on a pattern of `docs/ai/forbidden-patterns.txt`, on any address, on a link to a chat,
a session or the tool, on a `Co-Authored-By` line that is not exactly
`Co-Authored-By: Claude`, and on any other trailer that names a session or a model. It names
the commit and the line. The test runs it over `origin/main..HEAD` without merges; commits
with a committer date before the constant `JUDGED_FROM` are not judged, so branches open
when this landed are not failed by what they hold. The pull request job fetches the whole
history and sets `MARIONETTE_REQUIRE_COMMIT_HISTORY`, which turns a missing `origin/main`
from a skip into a failure. `scripts/git-hooks/commit-msg` runs the same check on one
message through `MARIONETTE_COMMIT_MESSAGE_FILE`; it is switched on with
`git config core.hooksPath scripts/git-hooks`. A failure says what to do: never rewrite a
pushed branch; bring the work to a new branch as one clean commit and close the old pull request.

## Consequences

Messages already on main stay: removing them rewrites history, which only the owner decides.
Cost: a full clone in the job instead of a depth-one one (a few seconds for this history)
and one test that runs `git log` once; the hook compiles the test crate once per clone.

## Update, 2026-12-03

The messages from before the cutoff were cleaned by the one history clean-up (decision 0702),
so "Messages already on main stay" no longer describes them. The cutoff itself stays.
