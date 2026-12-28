# 0895: Bodies resting under water sleep

Date: 2026-12-26. Status: accepted. On decision 0483 (bodies in fluid). Focus 3
(performance).

## Problem

Each tick the fluid module gives physics the lift and drag of every body in water, and
physics added such a force the way it adds any force: waking the body. So no body in water
ever slept. One stone on the bottom still comes to an exact rest. Stones that touch do not:
the contact solver, never allowed to stop, moves a heap by a hair for ever. In cells of 1 m
or less each hair changes the water the stones push aside, and a stone that carries a
`FluidBlock` changes the ground, so the water never came to rest either. The dead band at
the seam of fine tiles does not help: these heads really change.

## Decision

`BodyForces` gets a third list, `steady`: forces of what a body lies in, listed every tick
while it does. The fluid module writes there. Physics treats a steady force so:

- A body the force carries (the net of weight and force is under 5 % of the weight: it
  floats or drifts) is kept awake, as before.
- Any other body is held up by something, or is moving. The force does not wake it, so it
  falls asleep by the usual rules (`PhysicsTuning`).
- A sleeping body keeps the very force it fell asleep under. It wakes when the new force is
  more than 2 % of its weight away from that one, so slow changes add up, and when the
  force stops.
- Under point gravity a steady force wakes its body as any force does: the wells already
  write the body's force every step.

The kept force is Rapier's own per-body force, which snapshots already hold, so nothing new
is saved. `forces` keeps its meaning: a force there keeps its body awake.

Rejected: rounding what a body pushes aside to coarser steps. It hides most of the creep,
still flips at the edge of a step, and leaves the bodies awake.

## Limits

- A steady torque that changes while its force does not (a flow turning about a stone) does
  not wake a sleeping body.
- Water a stone has stirred still takes its own time to rest: with stones that carry a
  `FluidBlock` in a fine tile over 4 m cells, about 12,000 ticks after they fell in.

## Results

Eight stones in a heap in water 1.5 m deep, release, four cores:

| | Before | Now |
|---|---|---|
| 6 m pool, 25 cm cells, all at rest | 0.15 to 0.17 ms a tick, water awake a quarter of the ticks, 8 bodies awake | 0.017 ms, all asleep |
| 4 m cells with a fine tile, stones with blocks, water at rest | 0.035 ms, 7 bodies awake | 0.017 ms, all asleep |

State hashes change in scenes where a dynamic body lies on something under water (of the
fluid examples, `fluid-floats`). The drift scene and scenes without such bodies keep theirs.

## Tests

`crates/engine-fluid/tests/bodies.rs`: `a_heap_of_sunk_stones_sleeps_and_so_does_the_water`,
`a_body_asleep_in_water_wakes_when_the_water_changes` (both fail without the change) and
`a_sinking_heap_saved_at_any_time_goes_on_the_same`.
