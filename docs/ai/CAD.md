# CAD models: STEP files

A game that designs its models in a CAD program can load the STEP file itself (`.step` or
`.stp`), with no glTF copy in between (decision 0790, roadmap `docs/ai/roadmap/cad.md`). The
reader is the `engine-step` crate, safe Rust started from stepmesh 0.2; `engine-assets` turns
what it reads into a model (`crates/engine-assets/src/step_file.rs`, feature `step`, on by
default).

## Use

```
sproutyard op component_set '{"scene": "scenes/main.scene.json", "id": 7, "component": "Model", "value": {"asset": "models/shed.step"}}'
```

Anything that takes a model asset takes a STEP file: `Model`, bounds, pieces, `inspect`.

- **Parts.** Every solid is one part, named by its path in the assembly below the top
  product: `stage/part`, for example `4_roof/felt_blue.002`. An unnamed product is `@<id>`; a
  second solid in one product adds `@<k>`. Two uses of one product take their own
  occurrence names.
- **Pieces.** `shed.step#4_roof` is the stage alone, `shed.step#4_roof/felt_blue.002` one
  part. A piece keeps its place in the model, so a roof lifted out sits where it sat.
- **Units and layout.** Lengths are read in the file's units (millimetre, inch, any SI or
  conversion-based unit, per representation) and loaded in metres. The model is turned from
  the CAD layout (Z up, front facing -Y) to the engine's (Y up, front facing +Z). A file
  that is already Y up says so in its import settings: `"up_axis": "y"`.
- **Frames.** A part's vertices are in its own frame and its transform is the frame's
  placement, so a plank whose frame runs along its grain keeps that frame (grain coordinates,
  AST-21, read it).
- **Materials.** One material per material name, the part name before its first `.`
  (`wood_oak.014` is `wood_oak`), coloured by the colour of the first such part in the file
  (presentation styles: styled and over-riding styled items, RGB and predefined colours).
  Mapping names to engine materials is AST-20.
- **Normals** come from the true surface at each corner. Where faces meet at less than the
  smooth angle the normals are shared (smooth), at sharper edges they are split (hard). At a
  surface's singular point (the pole of a sphere or a blend patch's corner) the flat
  triangle normal is used.

## Import settings

A file `shed.step.import.json` beside the model (the same sidecar as every asset):

| Field | Default | Meaning |
| --- | --- | --- |
| `chord_mm` | 0.25 | Largest distance of the mesh from the true surface, mm (0.001 to 100). |
| `angle_deg` | 20 | Largest angle between neighbouring normals along a curve (1 to 90). |
| `smooth_deg` | 15 | Faces meeting within this angle share smooth normals (0 to 90). |
| `up_axis` | `z` for STEP | `z`: turn the CAD layout to the engine's; `y`: leave it. |
| `scale` | 1 | Extra scale on the whole model. |

The defaults suit a model 0.2 to 0.6 m tall seen from about 0.3 m. A model seen from
further away can take a coarser chord. The angle limit holds on small round parts (a thread,
a small fillet) down to triangles no longer than the chord, so they stay round; a model full
of tiny fillets costs triangles for it, and `angle_deg` 30 or 40 trades that roundness back.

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
- `cargo test -p engine-assets --lib step_file`: metres, Y up, materials, pieces.
- `tools/cad/make_fixtures.py` remakes the fixture (needs cadquery). Fixtures are made for
  the purpose. A game's own models never go into this repository.
- `cargo run -p engine-step --release --example step_report -- <file.step>` prints parts,
  failures, triangles and time for any file.

## Cost

Reading is done when the model loads, on one thread: about 0.03 s for the fixture and 2.7 s
for a 44-solid test building whose every plank is filleted (329,000 triangles). Peak memory
is about eleven times the file's size while it is read; the triangle limit stops a file
whose mesh would pass 4,000,000 triangles (a 792-solid filleted test building does at the
default settings). Converting once into a cached mesh so a game never reads STEP
while it plays is AST-18; until then use STEP files while making a game, not in a package.

## Not read

- PMI, drawings, sketches and other annotations; layers and visibility.
- Surface-only models (an open shell is `step.open_shell`) and wireframes.
- AP242 tessellated data and surface kinds other than those above, Bézier and offset
  surfaces (a part that has one is skipped as `step.unsupported`).
- Sheets thinner than the chord: where a bent sheet narrows to a knife edge or its patch
  collapses, the mesher adds no point on top of one already there, joins points that meet,
  drops fins of no thickness and flips a triangle that faces against the surface. What can
  remain is a triangle far under 0.0001 mm² facing either way: no visible fault.
- Textures: STEP has none. Grain coordinates and baked wear are AST-21; levels of detail
  AST-22; colliders per piece AST-19.
