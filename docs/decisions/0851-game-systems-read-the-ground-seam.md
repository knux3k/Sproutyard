# 0851: A game's systems read and dig the ground through the core seam

Date: 2026-12-24. Status: accepted. On decisions 0850 and 0333 (module seams).

## Problem

A game's own Rust systems could not ask how high the ground is without naming experimental
crates. `engine_terrain::height_at` reads one untiled terrain only, and on a round world the
core seam takes strip coordinates, not a point in space.

## Decision

- `engine-sdk` exports the seam (`GroundAccess`, `GroundFaces`, `GroundStoreAccess` and their
  request types), not the ground module's functions: a system builds without the module, and
  a world without it answers `None`. `Terrain` and `TerrainTiles` come with `terrain`,
  `StreamAnchor` with `cells`.
- `GroundAccess` gains `height_at` and `edit` (the pointer calls) and `height_at_point`,
  which takes a point in space on flat and on round ground. `GroundStrip` is the planet's
  cube map as a value: `xz` turns a point into what an edit takes, and a system that asks for
  many points makes it once, since finding the planet looks through the scene.
- `height_at_point` gives a height, the point on the ground and its unit normal in the same
  frame as the point. On a round world the seam's normal is in its face's flat frame, so the
  normal is worked out again from the same slopes on the sphere (face cells differ in size and
  the face's axes turn from place to place).
- Navigation's strip mapping moved to `round::Sphere::strip_mm`, so there is one copy.

## Proof

`crates/engine-terrain/tests/round.rs` digs under a point on the far side of a planet and
reads the lower ground; `crates/engine-sdk/tests/game_systems.rs` builds a digging system on
`engine_sdk` names alone.
