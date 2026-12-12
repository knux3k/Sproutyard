# 0746: CI runs the tests in four shares side by side

Date: 2026-12-12. Status: accepted.

## Context

After about 190 roadmap packages the CI test step ran 325 test binaries one test at a time.
Measured on 2026-12-12: the pull request's Linux job took 62 to 86 minutes (5.5 minutes of
build from a warm cache, 78 minutes of tests); main's Windows test step took 167 minutes (29
of build, 131 of tests); the Windows `stability` job 39 minutes. One test,
`fast_suite_passes_for_every_mode` in `crates/engine-cli/tests/stability.rs`, ran the whole
fast stability suite in debug: 17 minutes on Linux and 34 on Windows, a quarter of each run.
The owner asked for faster CI and kept the full run for releases.

## Decision

- The `test` job of `.github/workflows/ci.yml` is a matrix of four shares per system. Each
  share runs `cargo nextest run --profile ci --partition hash:k/4` (profile in
  `.config/nextest.toml`: one test at a time, no fail-fast, no retries). Together the four
  run every test that `cargo test` ran; doc tests run in share 1 with `cargo test --doc`.
- `fast_suite_passes_for_every_mode` is left out of the partition and runs in every share
  with `SPROUTYARD_STABILITY_SHARD=k/4`: it then runs the modes of the stability harness's
  own cost-balanced `--shard k/4` and checks it ran exactly those. Unset (a plain
  `cargo test`), it runs every mode as before.
- Format, the clippy runs, the feature builds and the drift hash move to a `checks` job per
  system beside the shares.
- The release-build `stability` job cuts Windows in two (`--shard 1/2`, `2/2`); Linux runs
  whole.
- Pull requests still run every Linux test; main still runs everything on both systems.
  CI also runs in full on a `v*` tag and when started by hand (`workflow_dispatch`, any
  branch).

## Why

- Nothing is skipped: the same tests run, only on more runners at once. The time of a pull
  request's check drops to about a quarter of its test time plus one build.
- `hash:k/4` places each test by its name, so each share gets a slice of every slow binary
  (`starter`, `kits`, `render`) with no timing table to keep, and a new test does not move
  the others. `count:k/4` was tried and rejected: it deals each binary's tests starting at
  share 1, so the many binaries with one to three tests all pile onto the first shares.
- cargo-nextest runs each test in its own process, so a test that panics or hangs cannot
  take the rest of its binary with it.

## Rejected

- Running only the stability modes a change touches: almost every change is to engine
  crates that every mode uses, so the selection would be wrong or empty, and a missed mode
  would surface only on main.
- More tests at once on one runner: software rasterizers crashed with several GPU devices
  (docs/ai/ENVIRONMENT.md) and the timing tests expect a quiet machine.
- Building once and sending the test binaries to the shares (`nextest archive`): the debug
  binaries with debug info are several gigabytes, and a warm cache builds them in about six
  minutes.

## Cost

A pull request now takes five long runners instead of one (four shares, one `checks`), and
a main run about sixteen instead of eight; the runner minutes grow by about one build per
share. With 20 runners at once (decision 0260) fewer pushes fit side by side before checks
wait, but each one is done about four times sooner.

## Focuses

- Performance (3): the feedback loop of every package gets shorter; no test or budget is
  loosened.
