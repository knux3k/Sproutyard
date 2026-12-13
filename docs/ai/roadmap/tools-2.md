# Roadmap: tools for finding out what is wrong, second page (TLS)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" in
[tools.md](tools.md) and your package only. Started 2026-12-13 when tools.md reached the size
limit: TLS-14 to TLS-16 moved here unchanged. Decision numbers: the area's own (0630 to 0654).

## TLS-14 Script typings checked in the pull request gate

- Status (TLS-14): done 2026-12-02, PR 165, level usable
- Proof (TLS-14): `cargo test -p engine-script --test typings_check` (with `tsc` 5.9.3 and 6.0.2): the scripts of all games, the examples, the starter templates and one sample per `engine` call, entity member, job call and hook pass `--strict`; a planted wrong parameter type fails; no typings fault found. Gate cost: an npm install plus about 1 s. Linux cloud machine. Packages checked: SCR-1, CORE-2, CORE-3, CORE-4, AUD-3 typings among all.
- Unchecked (TLS-14): the job's own install step (first seen on this pull request's run).
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0649.
- Touches: the Linux job in `.github/workflows/ci.yml`, the tests that call `tsc`
  (`skeletons_type_check_with_tsc` in `crates/engine-port/tests/port.rs` is the
  pattern), a new test beside the script tests.

**Why.** The generated typings (`docs/ai/reference/sproutyard.d.ts`) are how an agent learns
the script API. The tests that type-check against them skip where `tsc` is missing, and it
is missing in CI, so SCR-1, CORE-3 and CORE-4 landed with the `tsc` check of their
typings unchecked. A wrong typing misleads every script written after it (first plan refresh,
decision 0331).

**Build.**
1. The Linux pull request job installs one pinned TypeScript version, named in one place.
   It is a tool of the job only: nothing shipped depends on it.
2. An environment variable set in that job turns a missing or unusable `tsc` into a failure
   of those tests; without it they skip as today.
3. A test type-checks with `--strict` against the generated typings: the scripts of the six
   proof games, the script examples, and one sample for each `engine` call and entity
   method (SCR-1's calls, `spawnPrefab` and an import among them).
4. Fix what it finds in the typings generator, never in a sample.
5. The test reads files from every area, so add it to "Right before merging" in the skill
   `engine-finish-change`; it runs there where `tsc` is present.

**Done when.** The gate runs the type checks and says what they add to its time; a planted
wrong parameter type in the typings fails the job; your proof line names the packages whose
typings are now checked.

## TLS-15 Commit messages are checked

- Status (TLS-15): done 2026-12-02, PR 158, level usable
- Proof (TLS-15): `cargo test -p engine-cli --test commit_messages`: planted commits (session link, address, longer credit) each fail naming the commit, a clean one passes, merges and commits before the cutoff are skipped; the hook refuses the same messages (run by hand). Job adds a full clone, a few seconds. Linux cloud machine.
- Unchecked (TLS-15): the pull request job's fetch of full history (first seen on this pull request's own run).
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0650.
- Touches: a new test beside `crates/engine-cli/tests/repo_hygiene.rs`,
  `docs/ai/forbidden-patterns.txt`, the history depth of the pull request job in
  `.github/workflows/ci.yml`, a new `commit-msg` hook in a tracked folder, the skill
  `engine-finish-change`.

**Why.** RULES.md rule 9 (decision 0016) wants commit messages without names, addresses or
links, and the AI credit as the plain trailer and nothing more. The hygiene test reads
files only. On the first day of parallel packages 26 of the 61 commits that reached main
(merge commits aside) carried a session link, a model name or an address, and a message
cannot be corrected once it is on main (decision 0331).

**Build.**
1. One check, used twice. It reads commit messages and fails on a forbidden pattern, on any
   address, on a link to a chat or a session, on a `Co-Authored-By` line that is not exactly
   `Co-Authored-By: Claude`, and on any other trailer that names a session or a model. It
   names the commit and the line.
2. A test runs it over the commits of the branch that are not on main, merges from main left
   out; the pull request job fetches the history that needs. Commits made before this
   package landed are not judged (by committer date), so an open branch is not failed by
   what it already holds.
3. A `commit-msg` hook runs the same check on one message. "Checks" in the skill
   `engine-finish-change` gains the one line that turns the hook on.
4. The failure text gives the remedy: do not rewrite a pushed branch. Start a new branch
   from main, bring the work over as one commit with a clean message, open a new pull
   request under the same title, and close the old one with a line that names the new one.

**Done when.** Planted commits with a session link, with an address, and with a longer
`Co-Authored-By` line each fail with the commit named; a clean branch passes; the hook
refuses the same three messages; the time the job gains is stated.

**Not in this package.** The messages already on main: the clean-up of 2026-12-03
rewrote them (DOC-7, decision 0702).

## TLS-16 Nightly alarms that clear and name themselves

- Status (TLS-16): done 2026-12-06, PR 228, level usable, real night pending
- Proof (TLS-16): dispatched dry runs on the branch (GitHub runners): audit run 47648801147 and soak run 47648798992 (`plant_fault`, mode filter) printed the title, red text and closing line and touched no issue; both YAML files parse. Decision 0651.
- Unchecked (TLS-16): a real scheduled night (close of issue 144, the stale notice with a real old run) is read after 2026-12-07 07:17 UTC; the dry run's shards all failed on the mode filter, so its red text is the missing-reports one.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: TLS-1, TLS-13.
- Decisions: 0651.
- Touches: `.github/workflows/stability-soak.yml`, `.github/workflows/dependency-audit.yml`.

**Why.** The first scheduled nights showed three faults in the alarm (second plan refresh,
decision 0332). The soak was green on 2026-12-05 and the nightly issue from an earlier red
night is still open: nothing closes it. The audit, finding advisories with no issue open,
would open one titled "Nightly soak is red". And TLS-1's record says the host skipped the
scheduled start on two days, which nobody was told.

**Build.** A green night closes the nightly issue with one line that names the run. Each
job opens an issue under its own title. Each job says in its summary, and in the issue
when one is open, when the other's newest scheduled run is older than 36 hours.

**Done when.** Dry runs (the pattern is `plant_fault`) print the closing line, the title and
the stale notice and touch no issue; one real night is read and recorded in the proof line.

**Later, not planned now.** A step-through script debugger, record and rewind of a live
session in the window, remote inspection of a packaged game on another device.
