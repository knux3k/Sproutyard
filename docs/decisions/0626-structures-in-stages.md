# 0626: Structures in stages: a piece file beside the model, one fixed compound, a support rule

Date: 2026-12-11. Status: accepted. Package PHY-16.

## Context

PHY-16 asked for buildings that grow through stages and break into pieces: a house raised
from foundation to roof, a wall blown open whose upper planks then fall. Open questions:
where the list of pieces lives, how a standing structure collides, how pieces are drawn,
what decides that a piece falls, and how it is saved and shared with a late joiner.

## Decision

- **A structure file beside the model** (`<name>.structure.json`): `model` (a glTF file),
  `stages` (names), `pieces[{name, stage, material, mass, rests_on, strength}]`. `name` is a
  node of the model (decision 0548's `file.glb#Name`), so the model is the one source of
  shapes and places; the file adds only what a model cannot say. Unknown keys, unknown
  nodes, duplicate names, a piece resting on itself or on an unlisted piece, and more than
  256 pieces are reported once as a `structure_error` event (code `structure.file`) and
  that structure stands as nothing; the scene still loads, as a live edit could not refuse
  the file either.
- **`Structure {pieces, stage, support}`** on an entity with a `Transform`. Pieces with
  `stage <= stage` stand. `StructureState {stage, standing, freed}` is written by the
  module and saved, so a broken house loads broken and a late joiner gets the same list.
- **Standing = one fixed body with a compound collider** of each standing piece's convex
  hull (hulls cached per file and scale). Rebuilt only when the standing list changes. One
  body per structure keeps 1,000 houses at 1,000 bodies, not 20,000.
- **Drawn through a bulk draw hook**, one draw per piece asset, from the hull meshes stored
  as game meshes `structure:<file>#<piece>` at load. No renderer change.
- **Changes are requests**, `StructureRequests {list}` in physics like `Blasts`: add or
  remove pieces, free pieces by name, or break around a point (`strength * (1 - d/r)` at
  the piece's box against the piece's `strength`). Operations `structure_set_stage`,
  `structure_break`, `structure_info`, and script calls `engine.structurePieces`,
  `engine.structureBreak` all append; the list is empty at the end of every tick.
- **Support rule**: a piece with `rests_on` stands while at least one piece it rests on
  stands (repeated until nothing changes); a piece with none rests on the ground. With
  `support: false` only broken pieces fall.
- **3D only.** A 2D game breaks things with plain bodies.

## Consequences

- Events: `structure_piece_added`, `structure_piece_freed` (why `break` or `support`),
  `structure_piece_removed`, `structure_fallen`, `structure_error`.
- Strength is per piece, not per joint: a wall plank breaks as a whole. Joints that bend,
  and pieces that split, are left for a game that asks.
- The house example (`examples/structures.scene.json`) has a reference image per stage.
