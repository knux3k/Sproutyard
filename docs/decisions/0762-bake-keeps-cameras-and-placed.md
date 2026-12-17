# 0762: The bake keeps cameras and placed entities; stand-ins follow the drawing eye

Date: 2026-12-17. Status: accepted. Package WLD-21 (decision 0335). Focuses 1 (modularity),
4 (graphics).

## Context

A game's round-world scale spike saw far stand-ins picked as if from the stream anchor, and
`world_cells_bake` moved its camera and the things its player had placed into cells. On
checking: the far draw already picks stand-ins from the eye the frame is drawn from
(`BulkDrawContext::eye`, the head for a headset), and the round test hung its camera on the
anchor only so the cut would keep it; a camera standing on its own went into a cell, where it
unloads with the cell and the view goes with it.

## Decision

- `world_cells_bake` leaves in the main scene every group that holds a `Camera` or the new
  marker component `Placed` (engine-cells), beside `StreamAnchor` and `RoundWorld`. Entities
  that refer to them stay with them, as before. A game marks what its player put down with
  `Placed` when it bakes a world it has played in.
- No change to picking: the proof is a test. A camera 1 km and 8 km from the anchor sees every
  cell within 12 km covered, by a live cell or a stand-in, as one at the anchor does, and its
  view matches a reference image (`far-views-round-away`).

## Consequences

- A baked scene keeps its camera where it was; existing bakes that relied on a camera going
  into a cell (none in the engine's examples) now keep it in the main scene.
- Not done: a frame with two views (split screen) picks stand-ins for the first camera only;
  hooks run once a frame.
