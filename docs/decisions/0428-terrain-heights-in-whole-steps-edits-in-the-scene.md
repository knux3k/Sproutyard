# 0428: Terrain is one component of whole-step heights; runtime edits are scene state

Date: 2026-12-07. Status: accepted. Package WLD-3.

## Context

Outdoor games need ground that is not a flat plane or a hand-made model. Until now a game
built a mesh in Rust and gave it a height field collider (decision 0180, PHY-4). The third
refresh (decision 0333) added two needs: edits made while a game runs are simulation state
(hashed, saved, the same bytes on every machine), and other modules (fluids, decision 0719;
navigation, NAV-6) read the ground without depending on the terrain crate.

## Decision

- **New crate `engine-terrain` with `TerrainModule`**, behind the agent feature `terrain`,
  not in the agent's default list (a game opts in); on in the CLI and Studio. A scene without
  a `Terrain` runs no terrain system, allocates nothing and hashes and draws as before.
- **Component `Terrain`**: `heights` (a greyscale PNG relative to the scene, 16 bits keep
  every step; empty for flat), `noise` (a recipe added on top: kind, seed, wavelength,
  amplitude, octaves; amplitude 0 is off), `columns` and `rows` (cells), `cell_mm` (cell
  side in whole millimetres), `step_mm` (one height step in whole millimetres), `layers` (up
  to four), `splat` (an RGBA image of layer weights; empty puts layer 0 everywhere) and
  `edits` (written by the module). The package named `size` and `height_scale`: sizes are
  `columns`, `rows` and `cell_mm`, and the scale is `step_mm`, so every height is a whole
  number of millimetres. The terrain's corner sits at the entity's position; it is axis
  aligned (rotation and scale are not applied), so a rectangle read in world millimetres is
  exact.
- **Heights are whole steps** (`u16`), the vertex grid is `(columns + 1) x (rows + 1)`. An
  image is resampled to the grid by nearest pixel, in integers. Noise goes through core's
  `noise::fbm2` (CORE-8) in `f64` and is rounded to steps once at build.
- **Edits are integer and in order.** `raise`, `lower`, `smooth`, `flatten` and `paint` work
  on vertices within a radius; the falloff is `((R^2 - d^2) / R^2)^2` evaluated in `i128` on
  millimetre offsets, so the same input gives the same bytes on every machine. Paint adds to
  one layer's weight and scales the others down so the four still sum to 255.
- **Edits are stored in the component** as one string per edited block of 64 x 64 vertices,
  `"<block>:<base64>"`: runs of unchanged vertices are skipped, changed ones carry the zigzag
  difference from the source, for heights and for each weight. The string of a block is
  written once per edit that touches it, never per tick, so the state hash (scene text)
  covers every edited block without a per-tick cost, and a save, restore or late join
  carries the edits with no module bytes.
- **Operations: three, not four.** `terrain_create`, `terrain_edit` (mode `raise`, `lower`,
  `smooth`, `flatten`, `paint`, several strokes per call in order) and `terrain_sample`.
  The package listed `terrain_sculpt` and `terrain_paint`; one edit operation keeps the tool
  listing within its budget (the lesson of PHY-5) and is one schema for an agent to learn.
  The three still add about 6.1 KB to the full tool listing (8.3 KB before their schemas
  were cut: `terrain_create` takes `noise` and `layers` in the component's own shape), so
  the full listing's limit goes up by 4,500 bytes and the full lean listing's by 4,500
  (386,331 and 198,874 measured with them on main 35ceebc; after the world cell operations
  landed, 391,000 and 202,000; after the fluid operations landed, 398,500 and 208,000). The core listings are unchanged (terrain is not in core).

## Consequences

- Modularity: one optional crate; the ground seam (decision 0430) is a core hook, so fluids
  and navigation read ground without linking terrain.
- Tokens: a 1 km terrain is a short component plus an image; edits are compact strings that
  `terrain_sample` and `terrain_info`-style reads never print.
- Performance: an edit costs the vertices in its radius plus one block encode and one chunk
  rebuild per touched chunk; a still terrain costs one change check per tick.
- Graphics: see decision 0429.
- Holes, overhangs, more than four layers, tiles and streaming stay out (WLD-9).
