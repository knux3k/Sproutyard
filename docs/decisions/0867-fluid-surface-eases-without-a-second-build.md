# 0867: A fluid surface eases without a second build

Date: 2026-12-24. Status: accepted. On decision 0439 (WLD-10). Focus 3 (performance).

## Problem

A surface mesh carries how far each vertex moved since the mesh before, and the shader eases
it by the frame's place between ticks. A mesh that stopped changing was then built once more
the tick after, with nothing left to ease, so a chunk that changed on one tick in four (a
coarse step every 4 ticks) was built twice for each change.

## Decision

`Piece::eased_at` keeps the draw tick of a mesh's last build if that build eased. The draw
hook passes the frame's place between ticks only for meshes built on the latest draw tick.
Every older mesh gets 1 (fully moved), so it shows where it ended, and it is not built
again. A chunk that changes again before that is built from its last mesh's heights, as
before, so each mesh starts where the one before it ended. A round chunk drops its frames once it has stood a
whole tick unchanged, as the settling build used to make it do.

## Results

Builds per change go from two to one for a chunk that changes now and then. A pond poured
into every tick changes every tick, so it gains little: the pour test scene measured the
same within noise.

Tests in `crates/engine-fluid/tests/draw.rs`:
- `a_changed_chunk_is_eased_once_then_settles_and_still_water_builds_nothing`: no second
  build, and the hook value goes from the frame's place to 1.
- `a_chunk_that_changes_again_before_it_settles_eases_on_from_its_last_mesh`: three rises
  on ticks in a row, each eased by the whole step from the last mesh.
