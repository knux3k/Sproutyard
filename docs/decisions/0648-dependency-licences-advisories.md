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
crate (all platforms, all features) against an allow list, reading SPDX expressions (`OR`
needs one acceptable side, `AND` both, `WITH` stays attached). The tests also plant a bad
dependency in synthetic metadata, and fail on an exception that no crate uses any more.
Exceptions: `symphonia*` and `triple_buffer` (MPL-2.0, file level, used unmodified). No new
dependency. `.github/workflows/dependency-audit.yml` runs `cargo audit` nightly (tool
installed in CI only) and reports to the `nightly` issue the soak uses. CODE-RULES.md rule 7
lists what to check before adding a dependency.

## Consequences

A new dependency with an unlisted licence fails the normal gate. Advisories show up within a
day, not at PR time, so a red audit is fixed on main by the owning thread. Cost: one `cargo
metadata` call per test run.
