# 0880: Modules with nothing to do build no queries in a tick

Date: 2026-12-24. Status: accepted. On decisions 0032, 0363. Focus 3 (performance).

## Problem

Almost every allocation in an idle tick came from building `QueryState`s in exclusive
systems. Building one walks every archetype and allocates its access sets. Hands, VR rigs,
music, job schedules, animators, gravity wells, held bodies, destroy marks and `Off` each
built theirs every tick, even in a scene that had none of them. The drift example made 160
allocations a tick and the six proof games made 150 to 286. A dhat profile (1,000 ticks
against 200, release with line tables) placed all 160 of the drift example's allocations in
those builds.

Three smaller costs had the same shape. Animation copied the whole rig map every tick
(one string per loaded model). Physics copied `ActionState` every tick (one allocation per
action name). `sync_joints` searched the joint list linearly for each built joint, which is
O(joints squared).

## Decision

- `engine_core::present::any::<C>(world)` says whether any entity has `C`, reading only
  archetypes, so it allocates nothing. Modules call it before building a query for a
  component that most scenes lack: hands, VR, music, job schedules, animators, gravity
  wells and zones, `KinematicHold`, `DestroyAt`, and the UI's two existing copies of the check.
- `Off` updates keep their three queries in the system's `Local`, as physics, terrain and
  scatter already do (#517). `engine_core::active::refresh` still builds its own for callers
  between ticks.
- Animation lends `Rigs` out of the world for the step (`try_resource_scope`), and so does
  physics with `ActionState`. Neither step reads those resources from the world.
- `sync_joints` uses a binary search: the list is sorted by id.

Results do not change. The drift hash is the same and `perf_compare` reports
`outputs_identical: true` on every case.

## Measured

On a 4-core cloud container (Xeon 2.1 GHz), release, `perf_suite` with `no_gpu`, against
main 9370953:

| case | allocations a tick | tick p50 ms |
|---|---|---|
| sim/drift | 160 -> 1 | 0.015 -> 0.004 |
| sim/scripts | 147 -> 9 | 0.051 -> 0.040 |
| sim/physics-3d | 267 -> 54 | within noise |
| sim/physics-2d | 232 -> 51 | 0.027 -> 0.015 |
| sim/animation | 235 -> 109 | within noise |
| sim/game-signal-yard | 286 -> 79 | 0.318 -> 0.251 |
| sim/game-dust-circuit | 285 -> 88 | 0.225 -> 0.156 |
| sim/game-cloudstep | 271 -> 73 | 0.156 -> 0.136 |

Allocation counts are exact. Times come from single runs and carry 15 to 40 percent noise,
but two runs agreed and every game case moved the same way (13 to 30 percent). A scene of 3,000 ball joints that sleep took 1.71 s
for 300 ticks with loading, and now takes 1.12 s, with the same hash.
