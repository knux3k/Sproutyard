# 0445: 2D shadows come from polar distance rows built on the CPU from occluder edges

Date: 2026-12-13. Status: accepted. Package TWO-3.

## Context

A 2D light (decision 0444) should stop at walls: solid tiles of a tile map and outlines
the game draws. The test has to be cheap for many lights, and the renderer must not learn
about tile maps (area rule: drawing goes through a hook a module fills).

## Decision

- **Occluders are edges in world XY** (`Segment2d = [x0, y0, x1, y1]`).
  `Occluder2d { points, closed }` gives an outline in the entity's local XY (2 to 64
  points). Modules add edges through `Occluder2dHooks`, beside `SpriteDrawHooks`; each hook
  hands over shared slices (`Arc<[Segment2d]>`), so a steady frame copies none.
- **Tile maps** build, per chunk and with its batch, the outline of their solid cells that
  are not one-way: every border between a solid cell and one that is not (or the map's
  edge), merged into straight runs. A chunk owns the top and left borders of its cells
  (and the map's bottom and right ones), so no edge is listed twice; it is rebuilt when its
  cells or the ring round them change. Edges are built whether a scene has lights or not,
  so a light added later needs no rebuild. Hidden maps give none.
- **Shadow rows.** For each light with `shadows`, the CPU fills a row of 512 directions
  with the distance to the nearest edge along each (edges outside the radius are skipped by
  a box and a distance test). The shader turns a pixel into an angle and a distance and is
  lit where its distance is within the row's, blending the two nearest directions so edges
  are soft. Presentation only, so plain `f32` maths is fine.
- **`edge_light`** (on `Darkness2d`): light goes that far into an occluder past the edge it
  meets, so the lit face of a wall shows while its far side stays dark.

## Focuses

- Modularity: the tile map crate fills a hook; the renderer knows edges, not tiles.
- Tokens: an outline is a short list of points; tile shadows need nothing written.
- Performance: per frame, the CPU cost is lights times nearby edges times the directions
  they cover; per pixel, two reads per light. Rows live in a storage buffer.
- Graphics: shadows with soft edges from walls and props; lit wall faces.

## Alternatives

- Ray casts per pixel against every edge in the shader: exact, but pixels times lights
  times edges; far over budget on software GPUs.
- Shadow geometry (quads stretched away from the light, drawn into a stencil or mask):
  one more pass and target per light per view.
- Physics rays from the tile colliders: only where physics runs, and only for maps whose
  ids fit a body key.

## Consequences

- An edge shorter than one direction step (about 0.7 degrees seen from the light) may
  leak; tile walls are a cell long or more.
- Parallax layers cast shadows where their cells are, not where they are drawn.
