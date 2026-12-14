# 0399: A light bake is a small binary file, the same bytes twice, with a scene key

Date: 2026-12-14. Status: accepted. Focuses 2 (tokens), 3 (performance), 1 (modularity).
Roadmap package REN-11.

## Context

The bake of decision 0398 has to live somewhere a scene names, load fast, come out the same
when nothing changed (so a game's repository does not churn and a test can pin it), and an
agent has to be able to tell that a bake no longer matches its scene without drawing.

## Options

1. JSON numbers: readable, but 8192 probes of 12 numbers is over a megabyte of text that no
   agent should read.
2. A PNG or EXR image of the grid: needs an image codec and a layout convention for 3D.
3. A small binary file with a header and half floats, beside the scene file.

## Decision

Option 3: `SYLP`, version 1, probes per axis, lowest probe, spacing, bounces, a 64-bit key of
the still scene, then 12 little-endian half floats per probe (red `[a, bx, by, bz]`, green,
blue; x fastest). 48 bytes of header; 147 probes are 3.6 KB.

- Same bytes twice: every sum of the projection runs in a fixed order in 64-bit floats and
  is rounded to half floats once; `light_bake` writes the file with `write_replacing`. Two
  bakes of one scene on one GPU and driver are equal (tested on the software renderer). A
  different GPU may round a texel differently: a bake is pinned per machine, not across
  machines.
- The key: FNV-1a over the debug text of what the bake sees (models with their places,
  materials and textures, lights, ambient, environment, sky, fog, the grid). `light_bake`
  with `check` reads the file without a GPU and answers `missing`, `damaged`, `stale` (other
  probes, other bounces, or a changed key) or `current`.
- The renderer reads the file when the frame's grid or file name changes and keeps it while
  probe counts and spacing match; where the grid stands comes from the frame, so a grid
  that moves with a world cell keeps its light.
- The file path is relative to the scene file and may not leave its folder
  (`light.bad_file`).

## Consequences

- An agent runs `light_bake` once after building a room and `light_bake` with `check` after
  edits; the answer is a state, a short hash and a note.
- A light bake is game data like a scene: it goes into the game's repository and package.
