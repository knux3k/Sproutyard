# 0649: Script typings are checked in the pull request gate

Date: 2026-12-02. Status: accepted. Focuses 2 (limited context), modularity.

## Context

`docs/ai/reference/marionette.d.ts` is how an agent learns the script API. The tests that
type-check scripts against it skip where `tsc` is missing, and it is missing in CI, so
several packages landed with the check of their typings never run.

## Options

1. Keep skipping: a wrong typing misleads every later script, unseen.
2. Install a pinned TypeScript in the Linux pull request job and make the tests fail, not
   skip, there. Samples and scripts are checked together.

## Decision

Option 2. The Linux job installs `typescript@5.9.3` (the version is the one line
`TYPESCRIPT_VERSION` in `.github/workflows/ci.yml`; also checked locally with 6.0.2) and sets
`MARIONETTE_REQUIRE_TSC`. A missing or unusable `tsc` then fails `skeletons_type_check_with_tsc`,
`imports_type_check_with_tsc` and the new `crates/marionette-script/tests/typings_check.rs`;
without the variable they skip as before. The new test type-checks with `--strict` the
scripts of every game, the example scripts and games, the starter templates and the samples in
`crates/marionette-script/tests/typings_samples/` (one use of every `engine` call, entity
member, job call and hook, an import among them). A test without `tsc` reads the typings and
fails when an `engine`, `Entity`, `Jobs` or hook member has no sample, so a new call cannot
land unchecked. A planted wrong parameter type in a copy of the typings fails the check.
A fault found goes to the typings generator, never to a sample. The first run found none.
Nothing shipped depends on TypeScript.

## Consequences

The Linux job gains an `npm install` (a few seconds) and about one second of `tsc`.
Anyone with `tsc` installed runs the same check in `cargo test`. The test reads files of
many areas, so it joins "Right before merging" in the skill `engine-finish-change`.
