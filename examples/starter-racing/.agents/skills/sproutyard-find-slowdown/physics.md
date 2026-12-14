# Physics cost and tuning (decision 0478)

`observe_physics` takes `session`, or `scene` with `ticks` (profiled, so `step_ms` is there),
and `top` (10, max 20). It reads; it never changes the hash.

- `dynamic`, `awake`, `kinematic`, `fixed`: bodies by kind; a still pile has `awake` 0.
- `islands`, `awake_islands`: groups of dynamic bodies that touch or are joined. Rapier wakes
  and solves a whole island, so one awake body in a big island costs the island.
- `pairs`, `points`, `joints`: touching collider pairs, their contact points, joints. The
  solver does about one row per point and two per joint: this is the cost, not the body count.
- `step_ms`: average ms per tick of the `physics` stage (absent on an unprofiled session).
- `top`: bodies by `points + 2 * joints`; `game: true` ids are game body keys.
- `tuning`: the numbers in force (`substeps` 4, `pgs` 1, `sleep_speed` 0.05, `sleep_time` 0.5
  are Rapier's own).

Fix by reading: `awake` high with a still scene means bodies that never sleep (a joint to a
moving body, a script setting `Velocity` every tick) or too strict sleep numbers. One body at
the top with many `points` is a mesh or hull collider touching a pile: use boxes.

Knobs: resource `PhysicsTuning { substeps 1-16, pgs_iterations 1-8, sleep_speed, sleep_spin,
sleep_time }`. More substeps hold stacks and joints stiffer and cost about linearly; a
higher `sleep_speed` or lower `sleep_time` sleeps sooner. Change one, run `observe_physics`
again with the same seed. Absent means Rapier's numbers and today's hashes.

See it: `observe_screenshot` with `debug: ["colliders", "contacts", "joints", "velocity"]`.
