# 0868: A fluid surface can hold while its water barely moves

Date: 2026-12-24. Status: accepted. On decision 0439 (WLD-10). Focus 3 (performance).

## Problem

Water in a gusty wind never rests: every coarse step moves it by about a millimetre, so
every wet chunk's surface was rebuilt once or more each cycle. On 1 km of land with a sea
at 8 m cells that was 15 meshes a tick and 0.7 ms; at 4 m cells, 42 to 58 meshes and 1.5 to
2.2 ms. Fewer chunks a tick (`chunks_per_tick`) only spread the same work.

## Decision

A new component `FluidSurfaceHold { mm }` (default 2) on a field with `FluidSurface`. A
changed chunk or fine tile still has its corners worked out, but its meshes are rebuilt
only when one of these is true:

- a full-detail corner stands more than `mm` from the height it was last drawn at;
- a cell turns wet or dry;
- a corner's colour moves a step (1/64);
- its flow moves a step (0.1 m/s);
- a tile's skirts change.

Otherwise the meshes drawn last stay, settled. Heights are compared with what was drawn,
never with the last step, so slow drift is drawn once it adds up to `mm`.

This is drawing only: the step, saves and state hashes never see it. Without the component
nothing changes. A separate component, not a new field on `FluidSurface`, so scenes saved
before still load.

Seams: a rebuilt chunk shows the water where it is, and a held neighbour stands at most
`mm` from it, so their shared corners are at most `mm` apart. Coarse chunks have no skirt,
so at a grazing angle a slit up to `mm` high can show along that edge while one side is
held. At 2 mm this is below a pixel at normal viewing distances.

## Results

To be measured on the gusty sea with two hands pouring (thread report).

Tests in `crates/engine-fluid/tests/draw.rs`:
- `a_held_surface_waits_until_its_water_moves_past_the_hold_then_draws_it_where_it_is`:
  0.5 mm a tick is held for four ticks and drawn on the fifth, 2.5 mm up; without the
  component every change is rebuilt.
- `a_held_surface_rebuilds_when_a_cell_turns_wet_and_its_seams_stay_within_the_hold`: a
  spreading puddle is redrawn as its cells turn wet; with water poured beside a chunk edge
  for 200 ticks, every corner two chunks share is drawn within 2.1 mm on both (with a hold
  of 20 mm the same test fails).

## Faster corner reading

A held chunk still works out its corners to compare. Each cell's look now reads its slots once
(the surface height reused the depth sum, which `Grid::surface_um` read again), skips the
dissolved tints when nothing is dissolved, and the hold's comparison checks the drawn cells
before the corners and rounds with plain casts. The values are the same bits as before.
Measured with instruction counts on a gusty 1 km sea at 8 m cells: corner reading 292 to 221
million instructions over 200 ticks (24 % fewer).
