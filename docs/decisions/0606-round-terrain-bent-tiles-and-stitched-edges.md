# 0606: Round terrain: bent tiles, stitched edges, reads per face

Date: 2026-12-11. Status: accepted. Package WLD-15 (round worlds), on decisions 0375, 0376,
0430 and 0605. Focuses 1 (modularity), 2 (tokens), 3 (performance), 4 (graphics).

## Context

Terrain tiles (WLD-9) are flat grids of whole-millimetre steps, drawn and collided per chunk,
edited by integer strokes and saved per tile. On a round world (decision 0605) they must lie
on six faces of a sphere, meet without cracks across face edges, keep every per-tile rule
(files, edit strings, streaming, save parts) and stay cheap.

## Decision

- **Where.** `TerrainTiles` on the entity that has `RoundWorld` is round ground: the strip
  of six faces (`tiles_x = 6 * tiles_z`), the face side `tiles_z * tile_cells * cell_mm`
  within 2% of a quarter great circle, the entity at the origin. Otherwise refused at load
  (`terrain.terrain`, with the numbers). No new field on `TerrainTiles` or the tile file.
- **Heights** are whole steps above the sphere along the line from its centre. Noise is
  three-dimensional noise at the vertex's place on the sphere, so faces meet by
  construction. A vertex that two or three faces share (an edge or a corner) is always
  computed at one copy, the one on the lowest face (`round::canonical_vertex`), so its
  direction and noise have the same bits on every face.
- **Meshes are bent when built.** The flat chunk mesh of WLD-3 (four detail levels with
  skirts) is built as before; each vertex `(x, y, z)` then becomes the face point
  `(s + x, t + z)` at height `y`, relative to the chunk's anchor (its low corner on the
  sphere), where the chunk is drawn. Normals are turned from the face grid into the sphere's
  frame at the vertex. Skirts hang toward the centre. Detail levels come from the eye's
  straight-line distance to the chunk's middle on the sphere. Cost: the trigonometry of the
  equal-angle map per vertex, at build time only, on the job pool.
- **Colliders** are the bent full-detail chunk without skirts, as a triangle mesh
  (`TriMesh { model: "mesh:<name>" }`) at the chunk's anchor. A height field cannot follow a
  sphere; the triangle mesh costs about the same to query for a 64-cell chunk.
- **Strokes across an edge.** A stroke is applied on its own face and on every face its
  circle (plus one cell) reaches, each in that face's grid extended past its edge
  (`Sphere::on_face`), each kept inside its face's tile columns (two strip neighbours that
  are not neighbours on the sphere never share a vertex). Then every face-edge vertex the
  strokes touched takes the height and weights of its copy on the lowest face, in every
  tile that holds a copy (stitching), and those tiles' edit strings are written. A stroke
  that reaches an unloaded tile on any face is refused before anything changes
  (`terrain.tile_unloaded`).
- **The ground seam per face.** Reads and the version and changed rectangles are in the
  strip's millimetres, so a rectangle inside one face reads as on flat ground. A rectangle
  that spans two faces reads nothing and `engine_terrain::read_refused` names
  `terrain.crosses_face`: the reader asks each face. `NavSurface` keeps its probe; taking
  its ground from the tiles is left for later.
- **Streaming.** A world cell of face `f` asks for the tiles of face `f` it overlaps; tiles
  follow cells across edges as cells do (decision 0605).
- **Operations** take a face where they take a place on the ground: `terrain_edit` strokes
  and `terrain_sample` points have `face` (then `x` is metres along that face);
  `terrain_tiles_info` reports `loaded_per_face`.

## Consequences

- A flat tiled terrain is untouched: its spec has no sphere and every path it takes is the
  old one (its look hash, file names, keys and bytes are the same).
- Bit-equal edges are proved by test (`round` in engine-terrain): every edge vertex of every
  face after load and after a dig across an edge, a body on the far side resting as on flat
  tiles to 0.1 mm, a character walking a great circle through four faces and a corner and
  coming back as close as on a smooth sphere collider. That walk ends about 4 mm out of its
  plane after a 517 m lap on any ground: the character's heading is turned in 32-bit floats
  each tick (physics, not this package); within 1 mm of the smooth-sphere walk.
- Very large planets draw chunks at absolute `f32` anchors (6 cm steps at 1,000 km); view-
  relative drawing of tiles is the same open point as for flat tiles far from the origin.
