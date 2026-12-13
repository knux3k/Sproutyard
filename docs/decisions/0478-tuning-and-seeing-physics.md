# 0478: Tuning and seeing physics: one optional resource, one read operation

Date: 2026-12-13. Status: accepted. Package PHY-6.

## Context

An agent that finds physics slow can see only the stage time (`observe_profile`) and cannot
say why, nor change Rapier's solver and sleep numbers without Rust. The package asked for a
tuning resource, an `observe_physics` operation, debug shapes and budgets for 1,000 and 5,000
bodies. Debug shapes for colliders, contacts and joints already landed with TLS-2 (decision
0631), so that part is met and needs no work here.

## Decision

- **`PhysicsTuning`** is a new optional resource (`substeps`, `pgs_iterations`,
  `sleep_speed`, `sleep_spin`, `sleep_time`), not fields of `PhysicsSettings`, so every scene
  without it keeps its hash. Its defaults are Rapier 0.36's own, and a scene with the defaults
  steps bit for bit like one without (tested). Ranges are checked on load: substeps 1 to 16,
  passes 1 to 8, sleep numbers finite and 0 or more.
- **What the knobs do.** Rapier 0.36's solver divides a step into `num_solver_iterations`
  substeps, so `substeps` is that number and not a separate loop. Sleep numbers go to every
  dynamic body's activation. Both are applied only when the tuning or the number of bodies
  changed (one comparison on a still scene); removing the resource restores Rapier's numbers.
  No new Rapier feature is used: these are plain parameters of a solver that is already
  deterministic (`enhanced-determinism`), so the same tuning gives the same bits everywhere.
- **`observe_physics`** (`session`, or `scene` and `ticks`; `top` 10 to 20) answers with body
  counts by kind and awake, islands, contact pairs and points, joints, the tuning in force,
  the physics stage's average ms (a scene run is profiled by the operation; a session shows it
  only if it was profiled) and the costliest bodies. Under 2 KB by default.
- **"Most expensive body" is a proxy**: contact points plus two per joint, because Rapier does
  not time bodies. Ties go to scene bodies, then the lowest id. Pieces of a compound body
  count for their body. The anchor body joints to the world hang from is not counted.
- Islands come from Rapier's persistent islands (`persistent_island_of`, marked test and
  debug introspection there): only equality of two ids is used, never the number itself, so
  this reads only a count.
- Cell-group worlds (a scene with `CellFrame`) have one world per group; the operation reads
  the single world and says there is no physics world for the grouped case.

## Listing size

`observe_physics` is in the `observe` group, so it is in the `core` listing: 2,700 bytes with
schemas, 1,000 lean (the lean listing stays under its ceiling). The core ceiling goes from
125,000 to 128,000 for it; `tests/budgets/tools/observe.txt` records the group. It was kept
in `observe` (not moved to a `physics_` name that `ops_find` hides) because agents look for
what is slow under `observe_*`, next to `observe_profile`.

The `resources/list` ceiling goes from 16,000 to 16,500: the new skill page adds about 100
bytes and main already stood at the edge after other packages' pages (16,115 measured).

## Budgets

`physics_budgets` in `crates/engine-cli/tests/engine_budgets.rs` (cloud Linux, release, 4
cores, a whole tick, towers of 10 cubes, sleeping off for the "awake" rows): 1,000 cubes 4.2 ms
(budget 8), 5,000 cubes 22.4 ms (budget 45), 5,000 cubes asleep 5.3 ms (budget 10). The last
row is the finding: a sleeping body still costs about 1 microsecond a tick in the per-entity
sync and write-back around the step, so a world of 5,000 sleepers pays 5 ms for nothing
moving. Skipping sleepers there is a later package, not this one.

## Not done

Debug layer for awake and asleep bodies; per-body step time; per-tick solver iteration
counts; 2D-specific tests of the operation (the code is shared with 3D through
`backend!()`).
