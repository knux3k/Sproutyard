# 0791: The STEP reader, engine-step, and how a STEP file becomes a model

Status: accepted (AST-17).

## Problem

The owner chose to read STEP with the engine's own crate started from stepmesh 0.2 (0790).
stepmesh as published reads a file into one mesh or fails whole, uses the platform's sines
and cosines, gives flat normals only and drops the assembly's names and colours. A game's
building needs every part by name, a bad part reported rather than the whole file lost,
smooth normals from the true surface, and the same bytes on Windows and Linux.

## Decision

- A new crate `crates/engine-step`, safe Rust (the workspace denies `unsafe`), copied from
  stepmesh 0.2.0 (MIT OR Apache-2.0; its licence files kept as `LICENSE-*.stepmesh`, and
  `engine_package::licenses` writes them into every package's THIRD-PARTY.txt). Dependencies
  `libm` and `spade`. It depends on no engine crate; `engine-assets` uses it behind the
  default feature `step`.
- One entry point, `engine_step::read(&[u8], &Settings) -> Result<CadModel, Error>`.
  `CadModel` lists the parts read and the parts not read (`Failure { path, code, reason }`).
  Each solid is meshed inside `catch_unwind`, so a fault in one becomes that part's failure
  (`step.internal`) instead of the file's; the bounds on the file (entities, depth, degree,
  knots, triangles) stay whole-file errors with stable `step.*` codes.
- Same bytes on every system: every sine, cosine, tangent, arc function and `hypot` goes
  through `libm` (trait `det::Det`); the decoder's `all` sorts entity ids, so no hash order
  reaches the output.
- Parts are named by their path below the top product, occurrence names first (two uses of
  one product differ by them), product names next, `@<id>` last.
- Normals: each triangle corner takes the surface normal at its parameter point, signed by
  the face's sense. Corners at one point are grouped by normal within the smooth angle (a
  sharp edge splits, a smooth seam joins); a corner normal more than 60° from its triangle
  (a singular point) takes the flat normal.
- Colours: styled and over-riding styled items, to RGB or predefined colours, bounded in
  depth and visits.
- In `engine-assets` (`step_file.rs`): one `Part` per solid, vertices in metres in the
  solid's own frame, its transform the frame's placement turned from Z up, front -Y to Y up,
  front +Z (`up_axis` `z` is the default for STEP). Rig nodes per assembly level and per
  part (named by path), parents first, so the existing piece syntax (`file.step#stage`)
  works and a piece keeps its place. One material per material name (text before the first
  `.`), coloured by its first part. Failures go into the model's bounded notes.
- Import settings gain `chord_mm` (0.25), `angle_deg` (20) and `smooth_deg` (15). 0.25 mm is
  under a pixel for a model seen from 0.3 m (1080 lines, 60° field: about 0.32 mm a pixel);
  0.1 mm made three times the triangles of hand-made glTF versions of real models for no
  visible gain. The angle limit applies to every triangle longer than 1.5 chords (stepmesh
  let triangles up to 10 chords skip it, which cost a 0.8 mm thread 18 % of its volume at
  0.25 mm); only true creases, where it can never be met, stop there.
- Thin sheets: a refinement point within 2 % of the chord of a corner of its triangle is not
  added (a collapsed patch maps many parameters to one spot), then the solid's points within
  0.1 µm are joined, triangles that lost a corner and opposite pairs on the same three points
  (fins of no thickness) dropped, and triangles facing against the true surface flipped with
  a neighbour. All keep the mesh closed. Measured on a set of real CAD models (kept out of the
  repository): edges shared by more than two triangles went from hundreds a model to none, backward triangles over 0.0001 mm² to none, every solid still read, and
  volumes within 2.5 % of OpenCASCADE's.
- Edges may be hyperbolas and parabolas (real models use them).
- Tests use one made-for-purpose file, `crates/engine-step/tests/fixtures/shed.step`
  (`tools/cad/make_fixtures.py`, cadquery), and damaged copies made by the tests; the shared
  hostile-input harness runs 10,000 mutations.

## Alternatives

- Use stepmesh as a crates.io dependency and wrap it: its one-mesh API, flat normals and
  platform maths are what had to change.
- A thread per solid now: kept for AST-18, which converts once and caches; until then the
  read runs on the loading thread.

## Focuses

- Modularity: a leaf crate with no engine dependency, behind a feature; STEP loads through
  `load_model` like any model, so nothing else learns a new kind.
- Context and tokens: one page, CAD.md; errors are short codes with a sentence.
- Performance: 0.03 s for the fixture, 2.7 s for a 44-solid filleted test building, on one
  thread (AST-18 removes this from play).
- Graphics: normals from the true surface instead of the facets; parts keep their frames
  for grain coordinates (AST-21).
