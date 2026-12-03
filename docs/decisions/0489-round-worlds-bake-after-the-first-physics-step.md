# 0489: Round worlds bake after the first physics step and keep off what they probe

Date: 2026-12-02. Status: accepted. Package NAV-3.

## Context

A round `NavSurface` with `probe` above 0 cast its ground rays while the scene loaded. Rapier's
broad phase is filled by the first physics step (decision 0486), so those rays saw no
collider: every cell was smooth ground at `radius`, and a wall that was only a collider in
the scene file was missing from the grid until a game called `rebake`. Agents walked
straight through it. Cells the probe does block had no clearance either, so agents that
went round a wall grazed its corners with their bodies.

## Decision

- **When**: a round surface that probes in a scene with physics (`PhysicsPlane` present) is
  built `pending`, like a flat area, and `nav_bake` (`Stage::Effects`, after that tick's
  physics step) probes all of its cells. Agents on it report `Waiting` for that one tick.
  Without physics, or with `probe` 0, nothing changes (load-time probe or smooth sphere).
  The probe itself is unchanged: one ray per cell centre, Rapier `cast_ray` under
  `enhanced-determinism`, results in cell order from `Jobs::map_chunks_heavy`.
- **Clearance**: on those surfaces, every walkable cell whose centre lies within
  `clearance` plus half a mean cell edge of a probe-blocked cell's centre (a wall, a slope
  steeper than `max_grade`, water) is blocked by one stamp in `grid.blocks`, kept in the
  per-cell `ledge` flags that flat areas already use for steps. Half a cell because the
  wall may stand anywhere in its cell; with a clearance under a cell the direct neighbours
  are still kept off it. A snapshot restore rebuilds the ring from the saved weights, so the
  snapshot format is unchanged. `rebake` re-checks the ring round the cells it probes.
- **`bake_with`** clears `pending`: a game's own terrain function wins over the probe that
  waits for the physics step (before, the probe would have overwritten it one tick later).

## Alternatives

- Fill Rapier's broad phase at load: moves the pair order of every physics scene's first
  step, so every pinned physics hash (decision 0486).
- Box casts per cell, as flat areas do: also see walls thinner than a cell, but change what
  every round world probes (rocks' sides, slopes) beyond what this package needs. Left as a
  later step if thin walls matter on round worlds.
- No clearance ring: measured on `planet-wall`, walkers' centres came within 0 m of the
  wall's corner; with the ring the closest is 0.30 m (radius 0.4, cells 0.65 m).

## Consequences

- Hashes that change (scenes with a `NavSurface`, `probe` above 0 and physics), at 1,000
  ticks, seed 1 (`marionette run <scene> --headless --ticks 1000 --seed 1`):
  - `examples/planet.scene.json`: 66e9f0ddd05533efac34e9c39b1ab15eeecbb274d09898978a921c3acdc6eef2
    to f6f5086e2126d573ca78bd1099a16d2035a17c8b4ffc8ce3961783ace5d7d860;
  - `examples/planet-crowd.scene.json`: bf996acdc1ee18082f37988f6168bbb385ea87265c92bb4c91024d09e47068a4
    to ea98d0193d11556085328f4145de0ecbc753b611e2255351d52d92f40675a2c9.
  Neither was pinned in a test. The drift hash and every scene without such a surface keep
  their hashes; flat areas are untouched apart from `bake_with`.
- A round wall blocks only where the ray starts inside it, so it must be taller than
  `probe`; a lower one is ground an agent walks over (round worlds have no step height).
  Walls thinner than a cell can be missed between cell centres.
- Cost moves from load to the first tick: `planet-crowd` (55,296 cells, 2,000 agents) loads
  in 93 to 108 ms and its first tick takes 8 ms (4 cloud cores, release); later ticks are as
  before. The ring costs one small flood per blocked cell, once per bake.
- Focuses: modularity unchanged (no new component or field); context: one skill sentence;
  performance as above; graphics untouched.
