# CAD models: STEP files

A game that designs its models in a CAD program can load the STEP file itself (`.step` or
`.stp`), with no glTF copy in between (decision 0790, roadmap `docs/ai/roadmap/cad.md`). The
reader is the `engine-step` crate, safe Rust started from stepmesh 0.2; `engine-assets` turns
what it reads into a model (`crates/engine-assets/src/step_file.rs`, feature `step`, on in
the CLI and Studio), and keeps the result so a file is read once (`step_cache.rs`, decision
0793).

## Use

```
sproutyard op component_set '{"scene": "scenes/main.scene.json", "id": 7, "component": "Model", "value": {"asset": "models/shed.step"}}'
```

Anything that takes a model asset takes a STEP file: `Model`, bounds, pieces, `inspect`.

- **Parts.** Every solid is one part, named by its path in the assembly below the top
  product: `stage/part`, for example `4_roof/felt_blue.002`. An unnamed product is `@<id>`; a
  second solid in one product adds `@<k>`. Two uses of one product take their own
  occurrence names.
- **Pieces.** `shed.step#4_roof` is the stage alone; it keeps its place in the model, so a
  roof lifted out sits where it sat. `shed.step#4_roof.felt_blue` is that stage's parts of one
  material merged into one part: one draw. `shed.step#4_roof/felt_blue.002` is one part, at
  its own frame's origin like a glTF node; a part name used in two stages is reached by its
  path (decision 0794).
- **Structures.** A structure file (`house.structure.json`, decision 0626) may name a STEP
  model and list its stages or parts as pieces: `{ "name": "4_roof", "stage": 3, ... }`.
  The standing collider is one convex hull per solid, so a stage of planks is as hollow as
  its planks; a freed piece falls as one hull of all its points. Colliders are the only way a
  STEP model reaches the state hash: a model with no collider, edited or swapped, changes
  none, and the same file gives the same hash on Linux and Windows.
- **Units and layout.** Lengths are read in the file's units (millimetre, inch, any SI or
  conversion-based unit, per representation) and loaded in metres. The model is turned from
  the CAD layout (Z up, front facing -Y) to the engine's (Y up, front facing +Z). A file
  that is already Y up says so in its import settings: `"up_axis": "y"`.
- **Frames.** A part's vertices are in its own frame and its transform is the frame's
  placement, so a plank whose frame runs along its grain keeps that frame; its texture
  coordinates follow it (below).
- **Materials.** One material per material name, the part name before its first `.`
  (`wood_oak.014` is `wood_oak`), coloured by the colour of the first such part in the file
  (presentation styles: styled and over-riding styled items, RGB and predefined colours).
  A material map draws them by name (below).
- **Normals** come from the true surface at each corner. Where faces meet at less than the
  smooth angle the normals are shared (smooth), at sharper edges they are split (hard). At a
  surface's singular point (the pole of a sphere or a blend patch's corner) the flat
  triangle normal is used.

## Material maps

A map (`town.materials.json`, decision 0795) says by material name how a model draws, for
every model that names it: glTF material names and STEP material names alike. Put
`"MaterialMap": {"map": "maps/town.materials.json"}` beside the `Model`.

```json
{
  "entries": {
    "masonry": {"roughness": 0.9},
    "wood": {"shader": "grain.wgsl", "params": [0.4], "textures": ["oak.png"]},
    "cloth": {"base_color": [0.2, 0.3, 0.6, 1], "shader": "cloth"}
  },
  "names": {"stone_grey": "masonry", "clay_red": "masonry", "wood_oak": "wood", "felt_blue": "cloth"}
}
```

- An entry is the engine's lit material (`base_color`, `metallic`, `roughness`) or a game
  shader with up to 16 `params` and 4 `textures` (as `ShaderMaterial`, docs/ai/SHADERS.md)
  starting from those values. A value left out keeps the part's own; parts that share an
  entry without a colour keep theirs in their vertex colours.
- `names` points names at entries; a name that is an entry's id needs no line. A name the
  map lacks draws in its own colour.
- Shader files and images are relative to the map; stored shader names and `game:`,
  `builtin:` images are not paths.
- Parts that share an entry are merged when the model loads: one draw per entry and per
  name the map lacks. Merged parts hang from no node (an animated pose does not move them);
  skinned and morphed parts stay apart and take the entry's colours, not its shader.
- A `ShaderMaterial` on the same entity wins: it draws every part.
- Refused maps name the file and entry: `material_map.read`, `.format`, `.no_entry`,
  `.bad_value`. An edited map reloads live (`assets_reload`); a broken one keeps the old.
- `asset_material_map {model, map}` lists covered names and entries, fallback names, unused
  entries and the parts before and after.
- Presentation only: a map changes no collider and no state hash.

## Import settings

A file `shed.step.import.json` beside the model (the same sidecar as every asset):

| Field | Default | Meaning |
| --- | --- | --- |
| `chord_mm` | 0.25 | Largest distance of the mesh from the true surface, mm (0.001 to 100). |
| `angle_deg` | 20 | Largest angle between neighbouring normals along a curve (1 to 90). |
| `smooth_deg` | 15 | Faces meeting within this angle share smooth normals (0 to 90). |
| `up_axis` | `z` for STEP | `z`: turn the CAD layout to the engine's; `y`: leave it. |
| `scale` | 1 | Extra scale on the whole model. |
| `grain_metres` | 1 | Metres of the model one texture repeat covers (0.001 to 1000). |
| `levels` | `surface` | Levels of detail: `surface` meshes the surfaces again, `simplify` uses the renderer's simplifier. |
| `wear` | off | Bake wear into vertex colours: `{"sources": [{"at": [x, y, z], "reach": r}], "ground": g}`. |

The defaults suit a model 0.2 to 0.6 m tall seen from about 0.3 m. A model seen from
further away can take a coarser chord. The angle limit holds on small round parts (a thread,
a small fillet) down to triangles no longer than the chord, so they stay round; a model full
of tiny fillets costs triangles for it, and `angle_deg` 30 or 40 trades that roundness back.

## Grain and wear

**Grain coordinates** (decision 0797). Every part gets texture coordinates in its own frame,
at `grain_metres` per repeat: V runs along the frame's Z (a plank's grain), U across it; a
face looking along Z (a plank's end) takes the frame's X and Y. Each part is moved by an
offset in [0, 1) made from its path, so two equal planks show different grain and a
re-import gives the same offsets. A part bent along a curve takes its frame's straight Z.

**Baked wear**, only with `wear` in the import settings: one colour per vertex holding data,
not a tint. The engine's own shading leaves it out; a game shader reads it as
`SurfaceIn.color` (`SHADERS.md`), through a material map or `ShaderMaterial`.

| Channel | Holds | 0 | 1 |
| --- | --- | --- | --- |
| red | Open air: the share of 64 fixed directions over the face's outer half (cosine weighted) in which nothing of the model stands. | shut in | open sky |
| green | One tone per part, from its path. | | |
| blue | Sources and ground: 1 at a source falling to 0 at its `reach`, 1 at the model's lowest point falling to 0 at `ground` above it; the larger counts. | far | at it |
| alpha | Worn edges: on a hard edge that turns outward, by its sharpness (a right angle is 1), times open air. | | worn |

`at` and the lengths are metres in the model as loaded (Y up, after `scale`). The bake runs
over the whole model at import (a tree of its triangles), is stored in the cache, and is the
same bits on every machine. Colours are per vertex, so a large flat face holds its values
only at its corners.

## Levels of detail

By default (`"levels": "surface"`, decision 0798) every solid is meshed twice more from its
surfaces: level 1 at a chord of 1/150 of the solid's own size (never finer than `chord_mm`)
and 1.5 times the curve angle, level 2 at 1/40 and 3 times (at most 70 degrees). The
renderer picks a part's level by the part's own size on screen (`LevelOfDetail`), so the
error stays about a pixel at the sizes it switches. Each level is closed like the finest,
carries its own grain coordinates and wear, and is stored in the cache. Where parts merge (a
material map, a `#stage.material` piece), level 1 leaves out parts under 1 % of the merged
size and level 2 under 4 %. Against the simplifier on the fixtures they keep two to five
times less error per triangle at level 2 and about the same at level 1; they add up to as
much import time again as the finest mesh. `"levels": "simplify"` gives the levels every
other model gets.

## Errors

A file the reader cannot take at all is an error with a stable code, never a panic, a hang
or memory beyond its bounds. The codes: `step.not_step`, `step.syntax`, `step.unsupported`,
`step.invalid`, `step.no_geometry`, `step.open_shell`, `step.not_closed`,
`step.triangle_limit` (the whole model passes 4,000,000 triangles), `step.face_layout`,
`step.settings`.

A part that cannot be read or meshed is skipped: the model loads without it and its notes
say `part <path> not read: <reason> (<code>)`. `step.internal` is a fault inside the reader
that was caught: report it with the file.

## Tests

- `cargo test -p engine-step`: `tests/read.rs` reads `tests/fixtures/shed.step` (12 solids
  covering planes, cylinders, cones, spheres, tori, B-splines, extrusions, revolutions, a
  face with a hole, an inner void, one product used twice) and damaged copies the tests
  make of it; `tests/hostile.rs` runs the shared hostile-input harness.
- `cargo test -p engine-physics --test structures_step`: `stages.step`'s roof stage as a
  structure piece, hulls per solid, the pinned hash with colliders, no hash without.
- `cargo test -p engine-assets --lib step`: metres, Y up, materials, pieces (`stages.step`
  repeats a part name in two stages); the blob's
  pinned bytes (on Linux and Windows), damaged blobs, cache hits and misses, a pack without
  the reader. `--test step_cache`: the second load reads no file.
- `cargo test -p engine-cli --test asset_reload step`: an edited file redraws after a reload.
- `cargo test -p engine-assets --lib material_map`, `-p engine-render --test material_maps`,
  `-p engine-cli --test asset_reload material_map`: codes, one draw per entry, fallback
  colour, live reload, no hash.
- `cargo test -p engine-assets --lib step_file`, `-p engine-render --test material_maps
  baked_wear`: grain along a plank, offsets per part, open air, tone, sources and ground,
  worn edges, the pinned bake (`wear.step`); the engine's shading leaves the bake out.
- `cargo test -p engine-assets --lib levels`, `--lib piece`, `-p engine-render --test
  step_levels`: closed levels, merged levels without small parts, both methods drawn; the
  ignored `level_numbers` prints the comparison (run with `--release --ignored`).
- `tools/cad/make_fixtures.py` remakes the fixture (needs cadquery). Fixtures are made for
  the purpose. A game's own models never go into this repository.
- `cargo run -p engine-step --release --example step_report -- <file.step>` prints parts,
  failures, triangles and time for any file.

## Cost

Reading is done the first time a model loads, on one thread: about 0.03 s for the fixture
and 2.7 s for a 44-solid test building whose every plank is filleted (329,000 triangles). Peak memory is
about eleven times the file's size while it is read; the triangle limit stops a file whose
mesh would pass 4,000,000 triangles.

## Cache and packages

The result is kept as a blob keyed by the hash of the file, its sidecar and the engine
version (decision 0793), so a file is read once until it or its settings change:

- A load looks in the game's pack, then the disk cache, then reads the file and writes the
  blob there. The disk cache is `SPROUTYARD_MODEL_CACHE`, else `sproutyard/models` in the
  user's cache folder; `off` turns it off; it keeps itself under 1 GB.
- A cached load costs hashing the file plus reading the blob: 0.008 s for that test building,
  0.037 s for a 146-solid one that takes 9.5 s to read. A `.glb` of the same mesh still loads
  several times faster, since nothing is hashed.
- `sproutyard package` writes every STEP model's blob into `game.pack`, and the packaged
  binary is built without the reader. A blob missing there is an error that says to package
  again.
- `assets_reload` and `--watch` take an edited file: it is read again, redrawn and given to
  its collider, and `state_hash` stays.
- A Rust game turns the reader on with the `engine-sdk` feature `step`.
- `engine_assets::step_cache::reads()` counts files read, for tests and profiling.

## Not read

- PMI, drawings, sketches and other annotations; layers and visibility.
- Surface-only models (an open shell is `step.open_shell`) and wireframes.
- AP242 tessellated data and surface kinds other than those above, Bézier and offset
  surfaces (a part that has one is skipped as `step.unsupported`).
- Sheets thinner than the chord: where a bent sheet narrows to a knife edge or its patch
  collapses, the mesher adds no point on top of one already there, joins points that meet,
  drops fins of no thickness and flips a triangle that faces against the surface. What can
  remain is a triangle far under 0.0001 mm² facing either way: no visible fault.
- Textures: STEP has none; grain coordinates and baked wear stand in (above). Grain along a
  bent part's middle line, and wear finer than the mesh's vertices, are not made. A level is
  not made per face: a solid whose coarser mesh fails repeats the finer one.
- A freed structure piece's collider is one hull, not one per solid.
