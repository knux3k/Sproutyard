# 0644: A weekly mutation run over the pure crates

Date: 2026-12-11. Status: accepted. Package TLS-10. Focuses 2 (limited context: the run
prints at most 6 KB of survivors), 3 (performance: weekly and never a pull request gate).

## Context

A green test suite says the tests pass, not that they would fail on a wrong engine.
`cargo-mutants` changes one operator or return value at a time and runs the crate's tests;
a mutant that still passes ("missed") is a place where a wrong engine would pass.

## Decision

- `.github/workflows/mutation.yml`: Sundays 03:17 UTC and on demand, one job per crate
  (core, save, net, input, nav), tool installed there only (`cargo install cargo-mutants
  --locked`, version pinned), never in the build. It reports caught, missed, timeout and
  unviable counts and the first 6 KB of survivors in the job summary and keeps the full
  lists as an artifact for 30 days. Survivors never turn it red: the list is the product.
- Scope is the crate's own tests (unit and `tests/`). A function that only other crates'
  tests reach shows as missed; that is a finding too.
- First report, `engine-save`, run here (4-core cloud Linux, debug, 3 jobs, 14 min):
  419 mutants, 241 caught, 121 missed, 54 unviable, 3 timeouts. The other four crates
  first run on GitHub (core is about 20,000 lines; too long for one container session).
- Triage, same crate: 8 new tests (`host.rs`, `migrate.rs`, `lib.rs`) kill 37 survivors:
  every load error code to its answer number (9), the slot menu texts and states
  (`labels`, `slot_entry`, 12), `utc_text` hours and minutes (3), `Migrations::versions`
  (3), the module name and reload list (3), and the rest of the same functions. A re-run of
  those three files: 204 mutants, 143 caught, 39 missed.
- The 39 left, justified: `SaveHost::attach/refresh/after_step/load/save/collect/finish/
  load_requested/problem/push_event` (30): the host drives a whole `Sim` and is proved by
  the agent and CLI save tests and the stability mode, not by this crate's own tests; the
  next step is a host test in this crate. `split_parts`/`join_parts` size comparisons (3):
  only change the order of equal-size checks, same bytes. `host.rs:68` unary minus on a
  documented constant: covered by the answer test only through `answer_for`, the
  constant's own sign is pinned by the same test, so the survivor is on a duplicate line.
  `migrate.rs parent` (2): the guard only matters on a path with no parent object, which the
  data format cannot express.

## Consequences

The weekly summary is read by whoever sees it; a package may be opened per crate to kill
its survivors. No simulation, hash or reference image changes.
