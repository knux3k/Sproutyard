# 0605: Round worlds: six faces side by side, positions in one frame

Date: 2026-12-11. Status: accepted. Package WLD-15 (round worlds, on decision 0447).
Focuses 1 (modularity), 3 (performance), 4 (graphics).

## Context

Decision 0447 designed round worlds as six cube faces pushed out to a sphere, a place being
`(face, cell, offset)` with each face's own flat cell grid, and a quarter turn of the offset
and velocity whenever an entity crosses a face edge. The package asks how `CellPosition`
carries the face so that every flat scene keeps its bytes and hashes. Two things need a
face: entity positions, and the surface grids (terrain tiles, world cells) that are flat
two-dimensional grids.

## Decision

- **Positions stay in one frame.** `CellPosition` and `Transform` are unchanged and carry no
  face: an entity on a round world is placed in whole three-dimensional cells of the planet's
  one frame, the planet's centre at the origin. Its face is a function of its place (the
  axis its direction from the centre is longest along, ties to the lower face). Crossing an
  edge therefore changes nothing on the entity: no offset or velocity is turned, physics
  groups, rays, sound, the relative-vector helper (WLD-12) and point gravity work across an
  edge and at the eight corners exactly as anywhere else. The face rotation of 0447 moves to
  where a flat grid is needed: the surface grids. This is cheaper (no table lookup per
  crossing entity at all) and keeps every flat scene's bytes.
- **`RoundWorld { radius_m, face_cells }`** (core component, on the planet entity, at most
  one per scene, its `Transform` at the origin of cell zero). Faces: 0 +X, 1 -X, 2 +Y, 3 -Y,
  4 +Z, 5 -Z. Each face is a square grid of `face_cells` by `face_cells` cells of
  `WorldCells.cell_m` on the ground; the face's side `face_cells * cell_m` must be within 2%
  of a quarter great circle (`radius_m * pi / 2`) so that a grid metre is a ground metre to
  within that (and the equal-angle stretch below). Refused otherwise (`round.size`).
- **Equal-angle cube sphere.** A face point `(s, t)` in metres from the face's low corner
  becomes the angles `a = (s / side - 1/2) * pi / 2`, `b` likewise, and the direction
  `normal + tan(a) * u_axis + tan(b) * v_axis`, normalised (`libm`, so every machine gets the
  same bits). Grid cells are at most 1.41 times larger in area at a corner than at a face's
  middle (gnomonic: 5.2).
- **The face strip.** In every flat index space (world cells, terrain tiles, the ground
  seam's millimetres) the six faces sit side by side along X: face `f` holds columns
  `f * n .. (f + 1) * n` and rows `0 .. n`. No existing type gains a field: `InCell`,
  `LiveCell`, `TileKey`, cell and tile file names and save part keys mean the same on a
  round world, read through the strip. A flat world never sees it.
- **The edge table** (core, `round::across`): for a face and a grid point past one of its
  four edges, the neighbour face and the point there, by a fixed quarter turn (one of four
  signed swaps of `(s, t)`), exact for whole cells. Fluids, weather and crowds (PHY-15)
  read it; a flat world has no `RoundWorld` and never calls it.

## Consequences

- A scene without `RoundWorld` runs, hashes and draws as before; nothing is looked up.
- Positions near a round world are as exact as WLD-12 makes them anywhere, so a character
  that walks round the world needs nothing from this package but ground.
- The decision of 0447 to turn velocities at an edge is replaced: only grid coordinates turn.
