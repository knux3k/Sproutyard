# 0756: Far stand-ins on round worlds

Date: 2026-12-16. Status: accepted. Package WLD-13, its round worlds part (far stand-ins:
decision 0448; round worlds: 0605, 0606). Focuses 1 (modularity), 3 (performance), 4
(graphics).

## Context

Decision 0448 baked and drew far stand-ins on flat ground only. A round world (WLD-15) put
its cells in the face strip, its ground above a sphere and its entities in the planet's one
frame, and the cut (`world_cells_bake`) still sorted entities by flat X and Z. A planet
showed only its loaded cells, and could not be seen whole from orbit except as bare ground.

## Options

1. A second set of keys per face (`face, x, z`) for stand-ins: new files, a new index and
   a second walk; every flat path doubled.
2. The face strip's keys as they are, with groups only where they stay on one face, and a
   place per stand-in that is flat or on a face.

## Decision

Option 2.

- **The cut.** With a `RoundWorld` in the scene a group goes to the strip cell of its root's
  place on the sphere (`Faces::cell_of`), as the running module puts it; flat scenes are cut
  exactly as before.
- **Keys and levels.** Stand-in files, names and `index.json` keep their form. A level is
  baked only when its side (1, 4 or 16 cells) divides `face_cells`, so no group spans two
  faces; the walk starts from the largest level that fits. `index.json` gains `round`
  (`radius_m`, `face_cells`); a world whose shape differs from the bake's draws none.
- **Place.** `far::Place` is `Flat { x, z }` or `Round { faces, face, s, t }`; a stand-in's
  positions are relative to its low corner on the sphere (computed in f64, stored f32), and
  the draw's translation is that point. Ground points are face points at their height above
  the sphere, their normals from neighbouring points, the skirt hanging toward the centre.
  Pieces are unchanged: models are already placed in the planet's frame.
- **Ground.** `GroundSource::on_face(face, u, v)` takes fractions of the face, so a cell's
  last point on a face's high edge is read on that face, never on the next face of the
  strip; `FarGround` (the tiled terrain) answers it per face.
- **Picking.** Distance is straight-line from the eye to a sphere of the group's side round
  its middle. A group is skipped when it is behind the horizon of a sphere 2% smaller than
  the planet even for a peak 10% of the radius high (generous: a skip never shows a hole).
  The largest groups' middles are computed once at load.

## Not done

Ground edited on a round world is not read back when its cell leaves (the ground seam reads
one face at a time), so its stand-in keeps the baked ground; kept entities are rebuilt. The
horizon margins are fixed fractions, not measured from the bake.
