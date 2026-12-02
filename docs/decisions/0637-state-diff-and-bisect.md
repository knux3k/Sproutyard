# 0637: State diff and finding the first different tick

Date: 2026-12-02. Status: accepted (draft while TLS-5 is built).
Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

Two different `state_hash` values say only that something differs. Finding what takes a
human an afternoon of printing scenes.

## Decision

To be filled in as the package lands: `state_diff`, `state_hashes` and `state_bisect`
operations (group `state`), one pure diff module in `marionette-core`.
