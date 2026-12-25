# 0797: Grain coordinates and baked wear for STEP models

Status: accepted (AST-21).

## Problem

A STEP file holds no texture coordinates and no surface detail, so a STEP model drew with
zero texture coordinates and flat colour: a grain texture could not run along a plank, and a
game shader had nothing that said where a part is sheltered, near the ground or worn.

## Decision

- Grain coordinates (`engine_step::grain`): per vertex, by the larger axis of its normal in
  the part's own frame: a face looking along Z takes (X, Y), others take the cross axis they
  do not face and Z. Lengths in millimetres divided by `grain_metres` (import setting,
  default 1 m per repeat), plus an offset in [0, 1) from the part's path (FNV-1a and the
  splitmix64 finaliser, top 24 bits), so equal planks differ and re-imports agree. Always
  made: they replace the zero coordinates.
- Baked wear (`engine_step::wear`), only when the import settings hold `wear`: red open air
  (64 fixed directions on a golden-angle spiral built by a fixed rotation, cosine weighted
  over the outer half, any-hit rays against a median-split triangle tree of the whole model,
  started off the surface by 1e-5 of the model's size), green a tone from the path, blue the
  larger of each source's and the ground's linear falloff, alpha convex hard edges (vertices
  at the same bits whose normals differ by more than 20 degrees, the other face's centre
  behind this face's plane) by sharpness times open air.
- Every number is the four IEEE operations and `sqrt` in `f32` and `f64`, integer hashing
  and a stable sort: no platform trig, no threads, no hash-map order. The fixture's bake is
  pinned in a test that Linux and Windows CI both run.
- The colours are data, not a tint: `MaterialData::vertex_data` marks them, the renderer
  then leaves `PARAM_VERTEX_COLORS` off, and game shaders read them as `SurfaceIn.color`.
  A material map cannot tint such parts by their colour (AST-20 does that through vertex
  colours), so parts with `vertex_data` merge per entry and own material, keeping their
  colour as the base colour where the entry gives none.
- The STEP blob stores the flag and the colours (blob version 3). Presentation only: no
  state hash moves.

## Rejected

- Wear as a texture: needs an unwrap the file does not give; per-vertex costs nothing more
  to draw and fits a stylised look.
- Random sample directions or `sin`/`cos` from the platform: not the same bits everywhere.
- Grain along a bent part's middle line from a sidecar: the file's own frames already give
  the grain of straight parts; bent parts are rare and wait for a need.
