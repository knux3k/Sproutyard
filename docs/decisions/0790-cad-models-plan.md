# 0790: CAD models (STEP) become assets, planned as AST-17 to AST-23

Status: accepted. Kernel chosen by the owner on 2026-12-23: the engine's own crate, started from stepmesh.

## Problem

A game on the engine designs its buildings in a CAD program and converts them to glTF
through another program before the engine can use them. It wants the STEP file to be the
only copy of a model: read by the engine, tessellated well at small scale, reachable piece
by piece, drawn with materials by name, given grain coordinates and wear, and converted
once into a cached mesh that a shipped game loads without a STEP reader. The engine's docs
and roadmap had no CAD or STEP work.

## Decision

- Seven packages, AST-17 to AST-23, on a new page `docs/ai/roadmap/cad.md` (the assets page
  is at its size limit). They keep the assets area's rules and add their own: kernel chosen
  by the owner, names as stage/part paths, the part's placement kept as its grain frame, a
  `<name>.cad.json` sidecar, convert once into the prepared-data layer, the cache identical
  on every system, looks never change a state hash, and no private model in the repository.
- The roadmap's own decision range (0340 to 0704) is used up, so 0791 to 0799 are set aside
  for these packages, named on their `Decision numbers` lines.
- The queue page lists them in the game's order of need, after the kernel choice.

## Kernel trial (2026-12-23)

Test buildings made for the purpose with a CAD library: an assembly building > stage >
part in millimetres, Z up, parts named `<material>.<number>` with colours; 72 % of faces
B-splines (many rational), the rest planes, cylinders, cones, spheres, tori, one linear
extrusion and one revolution; one solid with an inner void. Sizes 44 solids (776 faces,
3.8 MB), 146 (2,864 faces, 16 MB) and 792 (16,088 faces, 85 MB). Chord tolerance 0.2 mm,
4-core cloud machine, release builds. "Open edges" counts triangle edges used once after
welding coincident points within 0.1 µm, per solid: any is a crack.

| Kernel | Faces failed | Open edges | Time 146 / 792 solids | Peak memory, 792 |
| --- | --- | --- | --- | --- |
| stepmesh 0.2.0 | 0 | 0 in every solid | 3.9 s / 18.0 s (one thread) | 0.9 GB |
| foxtrot (git, 2026-12-22) | 0 | 156, 588 and 12 open edges in the three files (whole-file count) | 1.9 s / 6.6 s (four threads) | 1.3 GB |
| monstertruck 0.4.3 | 0 | 38,252 in the 792-solid file (416 solids) | 4.0 s / 16.0 s | 0.9 GB |
| truck 0.3 / meshalgo 0.4 | panics on the 44-solid file | - | - | - |
| OpenCASCADE 7.9 (Python binding) | 0 | 0 in every solid | 4.9 s / 25.1 s | 1.2 GB |

Damaged files (truncated, 200 flipped bytes, garbage, 200,000 nested parentheses, a face
that names itself as its surface, a dangling reference, a B-spline of degree 60,000, knot
multiplicities of two billion):

| Kernel | Result |
| --- | --- |
| stepmesh | 8 of 8 return an error with the reason, each within 0.1 s |
| foxtrot | 5 errors; panics on the huge degree; aborts trying to allocate 8 GB on the huge knots; reads the nested file as empty |
| monstertruck | aborts trying to allocate 16 GB on the huge knots; silently skips the bad face in three files |
| OpenCASCADE | crashes the process (segfault) on the nested and the flipped file; drops the bad solid without a report in four files (43 of 44 solids, no error) |

Accuracy: at 0.05 mm and 0.35 rad, stepmesh's solid volumes are within 0.4 % of
OpenCASCADE's exact volumes for 35 of 44 parts (33 within 0.1 %). The other nine are small
round parts (pegs, tori, a knob), 1.6 to 2.6 % low: the inscribed polygon that a 0.35 rad
angle step gives, as expected.

What each would cost the engine:

- stepmesh: MIT OR Apache-2.0, `#![forbid(unsafe_code)]`, one dependency (`spade`, already
  permissive), about 7,900 lines. One author, first published 2026-12. It fails a whole file
  on one bad part and gives no normals, colours or assembly paths: those would be added.
- foxtrot: MIT OR Apache-2.0, not on crates.io; its generated STEP parser is very slow to
  compile; normals and colours are there; cracks and panics would have to be fixed.
- monstertruck: Apache-2.0, a larger kernel (modelling, booleans); cracks in half the solids.
- OpenCASCADE: LGPL-2.1 with an exception; a C++ library of over a million lines built with
  CMake on each system (Windows needs MSVC builds of its own), linked through `unsafe` FFI,
  about 260 MB of libraries in the Python wheel used here. Built from source through the
  `opencascade` 0.3 crate on the same 4-core machine it took 26 minutes (another build
  shared the machine for most of it) and 1.4 GB of build output; Windows was not tried. In process it would take the
  engine down on a bad file, so it fits only as a separate import-time program.

## Alternatives

- Keep converting through another program: the game's ask is to stop doing that.
- Import into glTF files on disk and load those: two copies again, and the grain frame and
  stage names would have to survive the glTF step.
- OpenCASCADE as an import-time program: no cracks, but a C++ build on each system, crashes
  on damaged files and bad solids dropped without a report.
- foxtrot or monstertruck: faster or larger, but cracks, panics and unbounded allocation to fix.

## Owner's choice

On 2026-12-23 the owner chose the engine's own crate started from stepmesh's source. The
comparison on the game's six files runs in AST-23, on the owner's machine.

## Focuses

Modularity: a new crate behind a feature, used only at import; a shipped game carries the
cache, not the reader. Context: one page of packages and one docs page (`CAD.md`). Speed:
conversion leaves play time; loads read prepared meshes. Graphics: normals from the true
surfaces, levels of detail from the surfaces, materials by name in one draw per material.
