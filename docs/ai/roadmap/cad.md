# Roadmap: CAD models (STEP) as assets

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-23 (decision 0790), when a game on the engine asked to
keep its buildings as STEP files only, with no glTF made from them by hand. The packages
belong to the assets area (AST) and keep its rules; this page holds them because the assets
page is at its size limit. Decision numbers: 0791 to 0799 are set aside for these packages
and named on each one's `Decision numbers` line (the roadmap's own range is used up).

## Area rules

- The rules of [assets.md](assets.md) hold: parsers never panic, never hang and never
  allocate without a bound taken from the file size; a new dependency needs a licence check
  and must be safe Rust; a C or C++ library needs the owner's review first.
- **Kernel.** The owner chose on 2026-12-23 (decision 0790): the engine's own STEP reader
  and tessellator, a safe Rust crate started from the source of stepmesh 0.2 (MIT OR
  Apache-2.0, credited in the crate) and grown there. No C or C++ library is used.
- **What a CAD file is here.** A STEP file (ISO 10303-21, AP203, AP214 or AP242 geometry)
  that holds an assembly of closed solids, each with a name, a colour and a placement. The
  file's own units are read; the engine works in metres, Y up, front facing +Z. An import
  setting says how the file's axes map (Z up with front facing -Y is the usual CAD layout).
- **Names.** Every solid is reachable by its path in the assembly (`stage/part`), because a
  part's name may repeat in another stage. A part whose name has the form
  `<material>.<number>` takes `<material>` as its material name.
- **Grain frame.** A part's placement in the assembly is kept as its own frame (local Z
  along the grain, local X across it). It cannot be recovered from the shape, so no step
  may fold it away before UVs and wear are made from it.
- **Sidecar.** Data a STEP file cannot hold sits beside it as `<name>.cad.json` (today: wear
  sources, with position, reach and strength in the file's units). Validated at load with
  stable error codes that name the file.
- **Convert once.** STEP is read when the file or its settings change, never at play time.
  The result is a cached engine mesh in the prepared-data layer (AST-12). A packaged game
  ships the cache and no STEP reader.
- **Same everywhere.** The cache must be byte-identical on Windows and Linux for the same
  file and settings: tessellation uses only IEEE-exact operations and the pure Rust `libm`
  for sines, cosines and roots (never the platform's), and work split over threads is
  joined in part order. A collider made from the cache then hashes the same on both.
- **No hash change from looks.** Importing, re-importing or changing a model's tessellation,
  UVs or wear changes pixels only. Only a collider made from the model may change a state
  hash.
- **Private content.** The models that asked for this are not public. Tests use small STEP
  files the engine makes for the purpose (`tools/cad/`), damaged ones among them. No name,
  number, path or picture of the game's models enters this repository.

**Kernel trial (answered by the owner, see Area rules).** Measured on 2026-12-23 on test
buildings made for the purpose (44, 146 and 792 solids; 72 % of faces B-splines, the rest planes, cylinders,
cones, spheres, tori, one extrusion and one revolution; one solid with a void) and eight
damaged files, on a 4-core cloud machine. Decision 0790 has the table. In short:

| Kernel | Faces failed | Solids with cracks | 792 solids | Damaged files | Licence, build |
| --- | --- | --- | --- | --- | --- |
| stepmesh 0.2 (pure Rust) | 0 | 0 | 18 s, 0.9 GB, one thread | 8 of 8 clean errors | MIT OR Apache-2.0; one dependency (`spade`), no `unsafe` |
| foxtrot (pure Rust) | 0 | some open edges | 6.6 s, 1.3 GB, four threads | 2 panics, 1 abort on memory | MIT OR Apache-2.0; not published, a very slow generated parser |
| monstertruck 0.4 (pure Rust, truck fork) | 0 | 416 of 792 | 16 s, 0.9 GB | 1 abort on memory | Apache-2.0 |
| truck 0.3 | panics on the test file | - | - | - | Apache-2.0 |
| OpenCASCADE 7.9 (C++) | 0 | 0 | 25 s, 1.2 GB | 2 crashes (segfault), bad solids dropped without a word | LGPL-2.1 with exception; a C++ build, `unsafe` FFI |

The owner chose the first, grown with per-part errors, assembly paths, colours, surface
normals and threads. The game's six files are checked by AST-23.

## AST-17 STEP files as models

- Status (AST-17): done 2026-12-23, PR 521, level usable
- Proof (AST-17): `cargo test -p engine-step` (made fixture: every solid closed, volumes against OpenCASCADE, inch units, damaged copies cost one part or give a code; 10,000 hostile mutations); `cargo test -p engine-assets --lib step_file` (metres, Y up, stage and part pieces); one-time run on private real models: every solid read, no edge on three triangles, volumes within 2.5 %. Linux cloud container.
- Unchecked (AST-17): mesh bytes on Windows (AST-18's pinned blob checks them).
- Tier: Opus. Size: L. Wave: 2. Escalate any change to how glTF models load.
- Needs: none.
- Unlocks: AST-18 to AST-23.
- Decision numbers: 0791, 0792.
- Touches: a new crate, engine-step (below `engine-assets` in the crate map),
  `load_model` in `crates/engine-assets/src/lib.rs` (one branch by extension),
  `crates/engine-assets/src/import_settings.rs`, `tools/cad/` (fixture maker), a fuzz target
  (TLS-8), a new page CAD.md in docs/ai.

**Today.** A model is a glTF, FBX or Unity/Unreal export. A game that designs in CAD keeps a
second copy of every model as glTF, made through another program.

**Build.**
1. Read STEP: the exchange structure with bounds from the file size (entity count, list
   depth, string length, control points, knots and degree), units per representation,
   the assembly (products, placements, names), colours from presentation styles.
2. Surfaces: plane, cylinder, cone, sphere, torus, B-spline (rational too), linear
   extrusion, revolution; trimmed faces with holes; edges as lines, circles, ellipses and
   B-spline curves. A solid with inner voids keeps them.
3. Tessellate each solid closed: one shared polyline per edge for the faces on both sides,
   so no cracks; chord and angle tolerance per file (import settings), with a default for a
   building 0.2 to 0.6 m tall seen from 0.3 m. Normals from the true surface: smooth where
   faces meet smoothly (angle below a setting), split at real edges.
4. A part that cannot be read or tessellated is skipped and reported by its path with the
   reason (bounded notes, as `load_model` does); the other parts load. A damaged or hostile
   file is an error, never a panic, a hang or memory beyond the bound.
5. `.step` and `.stp` load as a Model asset like `.glb`: one part per solid, its material
   from its name and colour, its own frame kept (area rules).
6. A new page, CAD.md in docs/ai: how to use it, the import settings, and what is not
   read (no PMI, no drawings, no surface-only models, no AP242 tessellated data).

**Done when.** Fixtures made by `tools/cad/` (one per surface kind, a trimmed face with a
hole, a void, an assembly three levels deep, inch and millimetre parts, a part repeated by
two placements) load with every solid present and every solid's mesh closed (each edge used
by exactly two triangles); a test checks volumes against the exact solids within the chord
tolerance; damaged fixtures (truncated, flipped bytes, garbage, a self-reference, a dangling
reference, a huge degree, huge knot counts, deep nesting) each give an error with a stable
code; one bad part among good ones is reported by name and the rest load; the fuzz target
runs without a crash; the drift hash and every reference image are unchanged.

## AST-18 Convert once, cache and reload

- Status (AST-18): done 2026-12-24, PR 525, level usable
- Proof (AST-18): step_cache tests (counter, pinned blob, pack without reader), asset_reload step test; a packaged test game draws a STEP model with no reader; made 146-solid building read 9.5 s, cached 0.037 s; pictures against glTF checked privately.
- Unchecked (AST-18): Windows run of the pinned blob (next full run); a pack also holds the STEP file; hashing it is most of a cached load.
- Tier: Opus. Size: M. Wave: 2.
- Needs: AST-17, AST-12, AST-1.
- Decision numbers: 0793.
- Touches: `crates/engine-render/src/prepared.rs` (a new prepared kind), `crates/engine-assets/src/lib.rs`,
  `crates/engine-package/src/` (the build step), the asset reload operation.

**Build.** A STEP model is imported when its file, its sidecar or its import settings
change: the result (meshes per part and level, names, frames, materials, colours, baked
vertex data) is written as a prepared blob keyed by the hash of all three and the importer's
version. Loads read the blob; a miss imports and writes it. A packaged game holds the blobs,
and the packaged binary is built without the STEP reader (a cargo feature), so a cache miss
there is a clear error. `assets_reload` and `--watch` re-import a changed STEP file in a
running session.

**Done when.** A second load of a fixture reads the cache only (no STEP parse, shown by a
counter); the cached result is byte-identical in a test that runs on the Linux and Windows
CI jobs; a packaged test game loads a STEP model from its pack with the reader compiled out;
editing the file in a live session redraws it and keeps `state_hash`; load time from cache
is measured next to the same mesh as `.glb`.

## AST-19 Pieces, stages and colliders from CAD

- Status (AST-19): done 2026-12-24, PR 545, level usable
- Proof (AST-19): `cargo test -p engine-physics --test structures_step` (roof stage removed and freed from the STEP file alone, hull per solid, pinned hash with colliders, none without); `cargo test -p engine-assets --lib step_file` (stage.material one part, repeated name by path). Linux cloud container.
- Unchecked (AST-19): pinned hash on Windows (next full run); a freed piece is one hull.
- Tier: Opus. Size: M. Wave: 2.
- Needs: AST-17; AST-18 for the hash test across systems; PHY-16.
- Decision numbers: 0794.
- Touches: `crates/engine-assets/src/piece.rs`, `crates/engine-physics/src/structure_plan.rs`,
  a test scene.

**Build.** Pieces by name, as glTF has them (decision 0548): `file.step#stage` is the whole
stage; `file.step#stage.material` is that stage's parts of one material, merged into one
draw; `file.step#stage/part` is one part. A structure file may name stages and parts of a
STEP model as its pieces, so a roof is lifted off or a wall broken with no glTF. Convex
colliders per piece come from the solids: one hull per solid from the cached mesh, a piece
is the compound of its solids' hulls.

**Done when.** A fixture building's roof stage lifts off as a structure piece in a test
built from the STEP file alone; a stage-and-material piece is one draw; a part name that
repeats in two stages reaches each by its path; the same fixture gives the same state hash
on Linux and Windows CI with its colliders; a model with no collider changes no hash.

## AST-20 Material maps

- Status (AST-20): done 2026-12-25, PR 594, level usable
- Proof (AST-20): `cargo test -p engine-render --test material_maps` (12 parts in 4 draws, two game shaders and a lit entry; uncovered map draws the same picture; first frame; live reload); `-p engine-assets --lib material_map` (codes); `-p engine-cli --test asset_reload material_map` (reload, broken map, no hash). Linux cloud container.
- Unchecked (AST-20): Windows; merged parts ignore an animated pose; skinned parts take no entry shader.
- Tier: Opus. Size: L. Wave: 2. Escalate before changing how `ShaderMaterial` draws.
- Needs: AST-17 for STEP names (glTF material names work without it).
- Decision numbers: 0795, 0796.
- Touches: a new optional component beside `Model` and `ShaderMaterial` in
  `crates/engine-core/src/`, `crates/engine-render/src/renderer/game_shader.rs`,
  `crates/engine-render/src/extract.rs` (one call), a schema and an operation.

**Today.** `ShaderMaterial` is one per entity, so a model whose parts need thirteen to
thirty-seven materials needs as many entities.

**Build.** A material map is a data file shared by many models: material name to a built-in
material, or to a game shader with its parameters and textures, with a fallback to the
part's own colour for a name the map lacks. A new component on a `Model` entity names a
map; the renderer draws each part with its entry, grouping parts with the same entry into
one draw. Validated at load with stable codes that name the file and the entry. An
operation lists which names of a model the map covers and which fall back.

**Done when.** One entity draws a fixture building of several materials, some built-in and
some game shaders, with draws equal to the number of distinct entries; a name missing from
the map draws in its colour and is listed by the operation; a changed map reloads live; a
scene without the component draws as before (reference images unchanged); no state hash
moves.

## AST-21 Grain coordinates and baked wear

- Status (AST-21): done 2026-12-25, PR 596, level usable
- Proof (AST-21): `cargo test -p engine-assets --lib step_file` (`wear.step`: V along a plank within 1 degree, offsets per part and per re-import, shut box darker in red, source and ground falloff, worn corners, pinned bake, no colour without wear); `-p engine-step --lib wear` (threads give the same bits); `-p engine-render --test material_maps baked_wear` (engine shading unchanged, game shader reads it). Linux cloud container.
- Unchecked (AST-21): Windows (the pin runs there in CI); grain along bent parts.
- Tier: Opus. Size: M. Wave: 2.
- Needs: AST-17, AST-18.
- Decision numbers: 0797.
- Touches: the engine-step crate (a new file per bake), import settings, CAD.md.

**Build.**
1. UVs in each part's own frame at a fixed real scale (an import setting, in metres per
   unit), V along the grain (local Z), U across it, with a small offset per part seeded from
   the part's path so no two planks match and a re-import gives the same offsets.
2. Baked wear, optional per file, written as vertex colour in the channels the engine's
   shaders read: red, open air (ambient occlusion over the whole model, from fixed sample
   directions); green, one random tone per part, from its path; blue, sources from the
   sidecar and closeness to the ground; alpha, worn outer edges (convex edges near the
   outside). Deterministic and the same on every platform (area rules).
3. CAD.md says which channel is which, so a game's shaders read them.

**Done when.** A plank fixture's V runs along its grain within a degree; two equal planks
get different offsets and the same ones after a re-import; a box inside a hollow fixture is
darker in red than one outside; a sidecar source raises blue around it and falls off by its
reach; the bake hashes the same on Linux and Windows CI; a file with wear off has no vertex
colour.

## AST-22 Detail levels from the surfaces

- Status (AST-22): done 2026-12-25, PR 598, level usable
- Proof (AST-22): `cargo test --release -p engine-render --test step_levels -- --ignored` (triangles, largest gap mm, silhouette px at the level's size on 1080 lines; surface / simplify): shed L1 4720 0.21 1 / 4258 0.35 1, L2 1680 0.44 0 / 2132 1.85 0; small L1 2760 0.13 3 / 2508 0.14 5, L2 830 0.29 3 / 1252 0.35 1; no open edges; import 0.07 / 0.06 s, 0.02 / 0.03 s. Surface is the default. Linux cloud container.
- Unchecked (AST-22): Windows; levels mesh on one thread.
- Tier: Opus. Size: M. Wave: 2.
- Needs: AST-17, AST-18.
- Decision numbers: 0798.
- Touches: the engine-step crate, the prepared mesh levels in
  `crates/engine-render/src/prepared.rs`.

**Build.** Lower levels made by tessellating the same surfaces more coarsely, and parts too
small to see at a level's distance dropped, as a choice beside the present simplifier
(meshoptimizer on the finest mesh). Measure both on the fixtures: triangles per level,
largest distance to the true surface, silhouette difference in `asset_view` pictures, cracks,
and import time.

**Done when.** A table in the package's proof line gives both methods' numbers on two
fixtures; the method that wins on error per triangle is the default for STEP models, and the
other stays a setting; levels from the surfaces are closed like the finest one.

## AST-23 The game's buildings, measured

- Status (AST-23): done 2026-12-25, PR 604, level usable
- Proof (AST-23): six game buildings, 145 to 2,004 parts, every part read, none failed; against each glTF from its camera, 0.4 to 2.1 % of pixels off by over 8/255 and at most 0.08 % by over 32/255 (contact shading), no missing faces, cracks or flips; the roof stage lifts off as a structure piece and frees as a body. Brief's 63 MB building: read 11.4 s, peak 735 MB, triangles 170,046 / 127,080 / 86,862, draws 1,021 or 12 with its map (glTF 47), cache load 0.08 s against the .glb's 0.009 s. Owner's files, Linux cloud container, read once.
- Unchecked (AST-23): Windows; building that structure took 59 s (hull per solid).
- Tier: Opus. Size: S. Wave: 2.
- Needs: AST-17 to AST-22; the game's STEP files on the owner's machine.
- Decision numbers: 0799.
- Touches: nothing in the repository but this package's record (numbers only).

**Build.** On the owner's machine, with the files kept there: import every building, take
`asset_view` pictures from the same camera as each one's glTF version, lift the roof stage
of the largest off as a structure piece, and measure the largest file's import time, peak
memory, triangles per level, draws with its material map, and load time from cache next to
its `.glb`. Report the pictures and numbers to the owner; record only the numbers here,
without names.

**Done when.** Every building imports with every part present and none reported failed; the
owner has the pictures (no missing faces, cracks, flipped or faceted curves); the roof lift
works from the STEP file alone; the numbers are in the proof line.
