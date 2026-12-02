# 0648: Dependency licences in the gate, advisories at night

Date: 2026-12-02. Status: accepted. Focuses 2 (limited context), 3 (performance).

## Context

`marionette_package::licenses` lists every linked crate's licence for a package, but nothing
refused a licence the project cannot ship, and nothing watched for security advisories.

## Options

1. `cargo-deny` in the gate: needs a tool install on every run and the network for advisories.
2. A test in `cargo test` that reads `cargo metadata --locked --offline`, plus a nightly job
   for advisories.

## Decision

Option 2. `crates/marionette-cli/tests/dependency_licenses.rs` checks every non-workspace
crate (all platforms, all features) against an allow list, reading SPDX expressions (`AND`
binds tighter than `OR`, parentheses group, `WITH` stays attached; malformed is refused).
The tests also plant a bad dependency in synthetic metadata, and fail on an exception that no crate uses any more.
Exceptions: `symphonia*` and `triple_buffer` (MPL-2.0, file level, used unmodified). No new
dependency. `.github/workflows/dependency-audit.yml` runs `cargo audit` 0.23.0 nightly (tool
installed in CI only; 0.21 cannot read today's database, which uses CVSS 4.0) and reports to
the `nightly` issue the soak uses. Only vulnerabilities turn it red. Notices (unmaintained,
unsound in parts we do not call) go to the run summary: about 30 exist today without a fix
we control (chrono, ttf-parser, atomic-polyfill unmaintained; heapless 0.7-0.9 through
dependencies), and a nightly red for them would teach everyone to ignore the issue.
The first run by hand found 8 wasmtime advisories, fixed in this change by a patch bump
(48.0.8 to 48.0.10, same major, same API). CODE-RULES.md rule 7
lists what to check before adding a dependency.

## Consequences

A new dependency with an unlisted licence fails the normal gate. Advisories show up within a
day, not at PR time, so a red audit is fixed on main by the owning thread. Cost: one `cargo
metadata` call per test run, and a `cargo fetch --locked` step before the tests in CI
(cargo downloads only the host's crates when building; the metadata of every platform needs
them all on disk).
