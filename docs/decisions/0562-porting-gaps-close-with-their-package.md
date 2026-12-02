# 0562: Porting gaps close with their package

Date: 2026-12-02. Status: accepted. Focuses 2 (limited context), modularity.

## Context

Every gap in the porting tables names the package that closes it (AST-11), but nothing turned
a row over when that package landed: after CORE-2 the rows for `SetActive` and `OnDisable`
still said gap, and two save rows said a script cannot ask for a save although
`engine.emit("save_request")` has done that since the save module landed.

## Options

1. A reminder in the roadmap text: it was already there and was missed.
2. A test: `every_gap_names_a_package_or_says_not_planned` also reads the status lines of
   the roadmap pages and fails on a gap whose named packages are all `done`.

## Decision

Option 2 (`crates/marionette-port/tests/table_names.rs`). The pull request that marks a
package done fails its own check until it turns its rows over, with the row and packages
named. A gap naming two packages stays until both are done. Turned over today: `OnDisable`,
`gameObject.SetActive` (CORE-2), `AudioSource.PlayClipAtPoint` (AUD-3), plus the stale
`OnEnable` note; the save rows now say a script asks for a save with a `save_request` event
and cannot ask for a load. The test now reads the tables and the roadmap pages, so it joins
"Right before merging" in the skill `engine-finish-change`.

## Consequences

A package's pull request may have to edit the two table files. Cost: one directory read
per test run.
