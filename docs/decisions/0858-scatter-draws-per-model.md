# 0858: A scatter is drawn as one bulk draw per model, not per square

Status: accepted (2026-12-30).

A scatter's bulk draw hook made one `BulkDraw` per square and model: two allocations each
(four for a swaying item, whose wind material was cloned), and, because the renderer keys a
game shader's group on the draw it came from, one GPU draw call per square for swaying items.

- The hook now appends each square's copies, in square order, to one draw per model, closed
  at 2048 copies. Which copies are drawn is unchanged: whole squares are still skipped by the
  view cone, far distance and thinning. Level of detail and shadow maps were already chosen
  per copy by the renderer and still are.
- The limit keeps several lists for the renderer to measure on as many threads; a single list
  per model measured slower.
- Saved scatter, square sizes and state hashes are untouched.

Not chosen: a way for a game to draw a scatter itself. It would have to publish placement and
thinning, and the cost measured here was in the number of draws, not in the engine making them.

Still open: any other bulk hook that pushes many draws with the same game shader material
gets one GPU draw call for each. Grouping equal materials in the renderer would fix that.

## Proof

Release, headless, software GPU, a 366 m square with four kinds and about 13,000 copies:

| | before | after |
|---|---|---|
| Hook, still | 0.17 ms | 0.09 ms |
| Hook, swaying | 0.33 ms | 0.12 ms |
| Scatter draws | about 2,100 | 8 |
| Draw calls over all passes, swaying | 5,494 | 122 |
| Preparing and recording a frame, swaying | 4.2 to 4.5 ms | 1.7 ms |
| Preparing and recording a frame, still | 1.8 ms | 1.6 ms |

Test: `crates/engine-scatter/tests/scatter.rs` (`a_model_is_drawn_from_all_its_cells_at_once`).
`examples/scatter-meadow.scene.json` renders byte for byte as before (90 ticks).
