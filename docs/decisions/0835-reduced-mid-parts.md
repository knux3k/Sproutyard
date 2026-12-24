# 0835: Mid bodies draw reduced large parts and the surface for the rest

Status: accepted (ANI-14, third part).

## Problem

A body of hundreds of parts costs the same at 40 m as at 4 m. Most small parts (a claw, a
scale) cannot be seen at mid distance, and the large ones carry more triangles than mid needs.
A part reduced on its own must still meet the surface and its neighbours, or mid bodies tear.

## Decision

- `anim_bake_parts` marks each variant and worn part large when its longest side is at least
  `large` (metres, default 0.1). A cap (`none`) always counts as large, so a cut limb stays
  closed at mid.
- When the renderer loads a library it builds, for each surface piece and each large part, a
  reduced copy keeping about half the triangles, with meshoptimizer's border lock: the open
  edges the weld put on the surface's vertices do not move, so reduced parts meet the surface
  and each other exactly as at near. A mesh too small to reduce (under the engine's level of
  detail minimum) or one the simplifier saves under a tenth on is drawn whole. Built with the
  `lod` feature; without it mid draws the full meshes.
- At mid a copy draws, per place, its large part reduced, or its place's surface piece
  (reduced) where the chosen part is small; a small worn part is not drawn. A copy changes
  level whole, so a body never mixes levels.
- Far copies draw the bake's far mesh or card, as before.

## Consequences

The file holds one more byte per variant; reduced indices are made at load and share the
vertices of their full meshes. The cost table of the pull request was measured with tubes too
small to reduce, so its mid rows equal its near rows; a real model with large parts is
needed to measure the saving.

## Cost

1,000 bodies of the test creature (3 joints), every one in view, render CPU (extract, prepare
and record, both eyes, median of 10 frames) on 4 cloud cores with the software renderer, from
`part_cost_table` (an ignored test in `crates/engine-agent/tests/body_parts.rs`, run in a
release build). Each place has two 24-triangle variants; the plain model costs 0.42 ms.

| parts per body | near | mid | far | instances (near) | library file | instance bytes |
|---|---|---|---|---|---|---|
| 25 | 1.81 ms | 1.76 ms | 0.58 ms | 25,000 | 168 KB | 1.8 MB |
| 50 | 2.59 ms | 2.94 ms | 0.58 ms | 50,000 | 336 KB | 3.6 MB |
| 100 | 4.26 ms | 4.09 ms | 0.46 ms | 100,000 | 673 KB | 7.2 MB |
| 200 | 9.04 ms | 8.66 ms | 0.65 ms | 200,000 | 1.3 MB | 14.5 MB |
| 400 | 16.9 ms | 15.4 ms | 0.56 ms | 400,000 | 2.6 MB | 29 MB |

Draws stay at the plain model's count at every size. The CPU writes each part instance (76
bytes, about 42 ns each), so render CPU grows with parts times copies: 500 near bodies of 200
parts cost about 4.5 ms. That is the measured reason for the GPU-written 8-byte instances the
plan has, the next ANI-14 step. GPU time was not measured (software renderer).
