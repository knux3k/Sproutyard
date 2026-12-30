# 0260: Fast pull request check, full suite after merge (merge queue not available)

Date: 2026-11-13. Status: accepted.

## Context

Every pull request had to be current with main, so each merge forced the next one to rebase and
wait for CI again. Measured on recent runs: the Linux test job took about 25 minutes of work and
the Windows one about 42 (the debug build was 8 to 14 minutes of that), yet a run lasted over an
hour end to end because jobs waited for runners. CI ran twice per pull request (the `push` and
the `pull_request` trigger both fired on a pushed branch), and every new push to a pull request
kept the older run going.

## Decision

- Triggers: `pull_request`, `merge_group` (kept so a queue can be turned on later) and `push` to
  `main` only. A pushed branch no longer runs a second copy.
- Concurrency: a newer push to a pull request cancels the older run. Main runs are never
  cancelled.
- A pull request runs the fast check: format, build and tests, clippy, network, lean builds and
  the drift hash, on Linux only.
- Main (and a merge queue, if one is ever on) runs everything: Windows, stability, timing
  budgets, valgrind and the simulated headset as well.
- One job, `CI gate`, is the check to require. It fails if any job it needs failed or was
  cancelled, and passes when a job was skipped on purpose.
- Dropped the separate `cargo build` step and made the Rust cache save only on main.
- A ruleset on `main` requires a pull request and the `CI gate` check, not an up-to-date branch,
  so merging one pull request does not force the others to rebase. Repository auto-merge is on.
- GitHub merge queue was tried and is not offered here: it needs an organization-owned
  repository and this one is under a personal account (owner chose to leave it, 2026-11-14).

## Consequences

- The wait per pull request is the Linux job; the rebase loop is gone.
- Windows, stability, budget, valgrind and headset failures show on main after the merge. The
  thread that merged fixes a red main first.
- Moving the repository to an organization would allow a queue: add the `merge_queue` rule to the
  ruleset and the full suite then runs before merge.

## Update 2026-12-02: the package workflow follows the same rule

The package workflow (decision 0140) came later with `push` and `pull_request` both on and
no concurrency rule, so the fault this decision removed from CI was back: a push to a pull
request started two copies of three jobs of 11 to 15 minutes, and older copies kept
running. Measured on pull request 119: four pushes in 13 minutes held all 20 jobs the
hosting plan runs at once, and the gating Linux job of the newest commit waited five
minutes for a runner behind package jobs of commits already replaced. With a dozen threads
pushing (decision 0330) the wait would grow without end.

- The package workflow runs on `pull_request`, on `push` to `main` and on demand. A pushed
  branch does not run a second copy.
- A newer push to a pull request cancels its older package run. Other runs are grouped by
  commit, so a package run on main is never cancelled or replaced.
- Nothing is checked less: the newest commit of a pull request still gets the packages,
  the packaged run and the ARM64 tests.
- A push to a pull request now starts four long jobs (the Linux check, two package jobs,
  the ARM64 tests) instead of seven.

Not changed: on main, a full-suite run that is still waiting is replaced when a newer merge
arrives, so one run can cover several merges. Step 8 of "Take a package" in ROADMAP.md says
how a thread reads that and who fixes a red main. It was needed: on 2026-11-14 and 15 main
stayed red through 20 full-suite runs in a row, each failing in the Windows test job that
pull requests do not run, while merges went on.

## Update 2026-12-02: a red run names everything

Seen on main the same day, with a dozen threads merging. A package added a test of the
whole repository (the surface file, decision 0695). Seven pull requests had been checked
before that test existed and merged after it, so main failed it. `cargo test` stops at the
first test file that fails, and the steps after the test step do not run once it has
failed. So for as long as main was red, no test file after that one ran there, on Linux or
on Windows, for ten merged packages, and the Windows tests run nowhere else.

- The test steps pass `--no-fail-fast` (the Linux and Windows tests, the tests under
  valgrind, the ARM64 tests): every test file runs after one has failed.
- The checks around the test step (lint, the network transport, the lean builds, the state
  hash) run unless the run was cancelled.
- A green run costs what it did. A red run costs at most a green one, and names all that
  is broken: on main, each thread still finds its own failure in the first run after its
  merge; on a pull request, one push shows every failure instead of one per push, and a
  push costs four long jobs.

Not changed: which jobs run where. Stale checks are the other half of the same event: a
check is as old as the last push. ROADMAP.md, "Take a package", step 8 now has a thread try
its branch with the newest main on its own machine right before it merges (decision 0330).

## Update 2026-12-27: formatting in parts

`cargo fmt --all` gives rustfmt the path of every library, binary and test file in one call.
On the Windows runner those paths reached 32,767 characters, the longest command line Windows
takes, once a branch added five test files: the step stopped with "The filename or extension is
too long. (os error 206)" and checked nothing. The step now names twenty packages a call, on
both systems, so it checks what it did. On Windows, a checkout at a long path meets the same
limit with `cargo fmt --all`: `cargo fmt -p <package>` formats what changed.
