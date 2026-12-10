# 0426: Paths are cubic Bezier segments sampled by an arc-length table

Date: 2026-12-10. Status: accepted. Package WLD-2.

## Context

Roads, walls, rails, rivers, patrol routes and camera rails are curves. Until now a curve was
many straight boxes (48 wall segments in one proof game, gap G15), and a moving platform or
a camera on a route was a script computing its own positions. Later packages build on
paths: platforms on rails (PHY-1 examples), camera rails (ANI-7), rivers (WLD-5).

## Decision

- **New crate `engine-path` with `PathModule`**, behind the agent feature `path`, in the
  default list (it is small, links only core and libm, and costs a scene without paths one
  empty-query check per tick). The package named the crate `sproutyard-path`; every crate is
  named `engine-*`, so it is `engine-path`.
- **Component `Path { points, closed, kind }`**, points in the entity's own space (its
  `Transform`, not its parents'), distances in the same units. `kind` is `Straight`,
  `Smooth` or `Handles`. Every kind becomes the same list of cubic Bezier segments: straight
  segments with their handles at a third, smooth paths as centripetal Catmull-Rom (alpha 0.5:
  no loops or cusps where points bunch up; the ends of an open path get a mirrored
  neighbour), handles as written (point, out handle, next in handle, next point; an open path
  has 3 per segment plus 1, a closed one 3 per segment). One evaluator serves all three.
- **Distance by a table.** Each segment is cut into steps of at most 0.25 units (8 to 1,024
  per curved segment; one per straight segment, which is exact). Each step's length is a
  three-point Gauss-Legendre integral of the speed |B'(t)| (a chord falls short by about a
  part in 50,000 on a tight bend; the integral is within about 1e-9), summed in `f64`.
  Sampling is a binary search, linear interpolation of the parameter inside the step, then
  two Newton steps on that step's own length (points bunched beside far ones make the
  parameter uneven within a step: 1.4 % error without them, micrometres with). Only
  `+ - * /` and `sqrt`, so every machine builds the same table and the same points.
- **Errors are refused, not guessed.** Too few points, a count that does not fit
  `Handles`, a non-finite point or two points in a row at the same place: the scene is
  refused at load with `path.path` and the entity; an edit made while running logs a
  `path_error` event and the path is skipped until it is fixed.
- **Moving along it: `OnPath { path, distance, speed, mode, face }`**, a separate component on
  the moving entity (never a field on an existing one). Each tick in the Logic stage (after
  scripts, before physics) `distance` grows by `speed` times the step and the entity's
  `Transform.translation` (and `Position`, if it has one) is set to the path's point there.
  `Once` holds at the end and logs `path_end` once; `Loop` wraps; `BackAndForth` reflects at
  each end and flips the sign of `speed`, so the direction is scene state. `face` turns the
  entity's -Z along the path with the path's +Y up (`vmath::basis`). A kinematic body moved
  this way carries its riders (PHY-1). `distance` and `speed` change in the component, so
  they are hashed and saved; the curves are derived and rebuilt when `Path` changes (one
  change-tick check per path per tick).
- **Scripts: `engine.pathAt(path, distance)`** through a core hook `PathAccess` (as
  `TileAccess`): world position, unit direction and length, or null. It uses the module's
  cached curve when it is current, and builds one when a script changed the path this tick.
- **Operation `path_sample`**: kind, length, segments, and up to 64 world points and
  directions at given distances or in even steps.

## Consequences

- Modularity: one optional crate; scripts reach it through a core hook and do not link it.
- Tokens: a 190 m oval wall is 18 points and a 4-point outline instead of 34 boxes; a
  reading is bounded to 64 points.
- Performance (release, 4 cloud cores, `engine_budgets path_budgets`): a 2.1 km smooth path
  of 201 points builds in 0.17 ms (an 8,601-entry table, 16 bytes each), 10,000 points
  along it take 1.05 ms, a tick of 1,000 riders is inside 1.5 ms.
- Graphics: none by itself; decision 0427 draws along paths.
- Not done: arcs as a kind of their own (handles at 0.5523 r give a circle within 0.03 %),
  paths that follow their parents' transforms, speed profiles along a path.
