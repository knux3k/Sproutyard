# 0637: State diff and finding the first different tick

Date: 2026-12-02. Status: accepted. Focuses 2 (limited context), 3 (performance), 1
(modularity).

## Context

Two different `state_hash` values say only that something differs. Finding what took a
read of two printed scenes.

## Decision

- `marionette_core::state_diff` is a pure module over `SimSnapshot` text: `diff` (entity id,
  component, JSON-pointer field, both values; sorted, so the same two inputs give the same
  report; counts per type cover every difference, the list only the first `limit`),
  `type_hashes` (SHA-256 per component or resource type in entity id order) and `owners`
  (which module registers a type, found by registering each module into a copy of the
  built-in registry). No world is touched, so a diff cannot change the simulation, and
  `sim.rs` is unchanged.
- Operations in a new group `state` (not in the `core` preset): `state_hashes`, `state_diff`
  and `state_bisect`. A state is a live session (or one of its snapshots), a save slot or a
  scene file. Values longer than 120 bytes of JSON are cut, and the default list is 8
  differences, so a report stays under 2 KB.
- `state_bisect` starts two fresh simulations (from a scene, or from a live session's
  current state, which stays as it is), checks the start and the end, then halves the range
  using `save_state` and `restore` so each probe runs only from the last agreeing tick.
  It assumes a difference, once made, stays visible. It compares `state_hash`, so module
  bytes only show in the final diff.
- Clocks: a different tick or generator state is reported as the type `<clock>`.

## Four focuses

Modularity: one pure module and one operation file. Context: bounded output. Performance:
two 10,000-entity scenes diff in about 130 ms in a debug build (limit asserted: 2 s); the
search costs about the run length plus one step per halving.
