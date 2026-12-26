# 0795: Material maps, one draw per entry

Status: accepted (AST-20).

## Problem

`ShaderMaterial` is one per entity, so a building whose parts need a dozen or more materials
needs as many entities, and a model of hundreds of parts draws once per part. The material
names (glTF names, STEP part names before the `.`) already say what each part is made of.

## Decision

- A material map is a `.materials.json` data file: `entries` (the engine's lit material, or
  a game shader with its params and textures, starting from colour, metallic and roughness
  where given) and `names` (material name to entry; a name equal to an entry id needs no
  line). Read and checked in `engine_assets::material_map`, refused under stable codes that
  name the file and the entry: `material_map.read`, `format`, `no_entry`, `bad_value`.
- `MaterialMap { map }` beside `Model` names a map. Extract makes the model's asset
  `model?map=file` (`?` cannot be in a Windows file name), so every cache keyed by the asset
  holds the mapped model apart, and `AssetChanges::reloads_model` reloads it when the model
  or the map changes.
- Loading such an asset applies the map: parts whose materials share an entry merge into one
  part in model space (normals by the inverse transpose), one per entry and one per material
  the map lacks, which keeps its own material. A part's colour goes into its vertex colours
  where the entry gives none. Skinned and morphed parts stay apart with the entry's material.
- `MaterialData` gains `name` and `shader`. The STEP blob stores the name (blob version 2).
- The renderer gives each game shader a mapped model carries a material slot after the bulk
  draws' (`GameShading::part_slot`, keyed by model upload and material). A part's slot is its
  entity's `ShaderMaterial` if it has one, else its material's: the grouping key already
  holds the slot, so parts of one entry are one group, one draw. `ShaderMaterial` itself
  draws as before. Game shaders sync after the frame's models are ensured, so the frame that
  loads a mapped model (a screenshot) already draws its shaders.
- `asset_material_map` lists covered and fallback names, unused entries, parts before and
  after.
- Presentation only: no system reads the component, so a map's contents reach no state hash.

## Consequences

- One entity draws the made shed's twelve parts of five materials in four calls (two game
  shaders, one lit entry, one fallback); a map that covers nothing draws the same picture.
- A mapped model's merged parts hang from no node: an animated pose does not move them.
  Skinned and morphed parts take an entry's colours but not its shader (the deforming pass
  draws with the entity's shader only).
- 0796, set aside for this package, is unused.

## Rejected

- Several `ShaderMaterial`s per entity, one per part: the scene would hold a list as long as
  the parts, per entity, where a shared file holds it once for every model.
- Grouping parts with one entry at draw time: each part is its own buffer, so it would
  still be a draw per part; merging once at load costs nothing per frame.
