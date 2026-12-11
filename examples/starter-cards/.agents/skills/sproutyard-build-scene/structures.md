# Structures: buildings raised in stages that break into pieces

Decisions 0626 and 0627. 3D only.

- **The file** `<name>.structure.json` beside a glTF model: `model`, `stages` (names), and
  `pieces`, each `{name, stage, material, mass, rests_on, strength}`. `name` is a node of the
  model; `rests_on` lists pieces it stands on (none = the ground); `strength` (default 1) is
  what a break must reach. At most 256 pieces. Example: `house.structure.json`.
- **In the scene**: `Structure { pieces, stage, support }` on an entity with a `Transform`.
  Pieces with `stage` at or below it stand, as one fixed compound collider, drawn by the
  engine. Raise `stage` (`structure_set_stage`) to build; `add`/`remove` change pieces.
- **Breaking**: `structure_break` with `pieces` by name, or `at` + `radius` + `strength`
  (reach falls to 0 at `radius`; a piece breaks when it is at least its `strength`). With
  `support` on, pieces whose `rests_on` all fell are freed too. Scripts:
  `engine.structureBreak(id, { at, radius, strength })`, `engine.structurePieces(id, { add })`.
- **Freed pieces** are ordinary dynamic bodies (`StructurePiece` names the piece): blasts
  throw them, water floats them, saves keep them. Freed pieces still lie where they stood:
  push them (`engine.blast` a tick later) for a collapse.
- **Caps**: `StructureLimits { freed_per_tick, freed_max }` (64, 512); past them pieces are
  removed with structure_piece_removed (why `cap_tick`, `cap_all`).
- **Events**: structure_piece_added, structure_piece_freed (why `break`/`support`),
  structure_fallen (nothing stands), structure_error.
- **Reading it**: `structure_info` (stage, standing and freed counts, bodies);
  `StructureState` holds the standing list.
