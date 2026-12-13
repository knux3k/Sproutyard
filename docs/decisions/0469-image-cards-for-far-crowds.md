# 0469: Image cards for far crowds

Date: 2026-12-13. Status: accepted. Package ANI-10.

## Context

ANI-8 (decision 0466) draws far crowd copies with a reduced mesh: 840 triangles for the knight
and one draw per mesh part. A crowd of 100,000 copies, most of them far, would still push 84
million triangles. A far copy is a few dozen pixels tall, so a picture of it does as well as
its mesh.

## Decision

- **Atlas.** When a bake is first drawn and its model is on the GPU, the renderer draws the
  model into an atlas (`renderer/crowd_atlas.rs`): every clip at 8 frames spread evenly over
  its loop (a clip without length: 1), each seen level from 12 directions round the copy (every
  30 degrees). Two RGBA8 images: base colour as sRGB with coverage, and the normal seen from
  the cell's camera (x, y), the depth toward it and the surface (0.5 when metallic plus 0.49
  times roughness). The cells are drawn with the crowd shader itself (same pose image, same
  materials): one instanced draw per mesh part, each instance a cell, moved into its cell by the
  vertex stage, so the atlas takes as many draws as the model has parts.
- **Size.** `engine_assets::crowd::card_atlas` lays the atlas out from the bake and the model:
  the card is as wide as the farthest any vertex gets from the up axis in any atlas frame and
  as tall as the lowest to highest vertex, 3 % margin each side. Cells are 64 pixels tall, or
  shorter in steps of 4 until the atlas fits 16 MiB and 4,096 pixels a side; under 16 pixels it
  does not fit and far copies keep the far mesh. `anim_bake_crowd` reports `cards` (cells, cell
  and atlas size, bytes), so the size is known per bake before anything is drawn. The knight
  (8 clips): 768 cells of 64 by 40 pixels, 4,096 by 480, 15,728,640 bytes.
- **Cards.** A far copy is two triangles standing on its up axis, turned toward the camera
  about +Y (`shaders/crowd_card.wgsl`, its own module so its bindings do not meet the pose
  image's). The vertex stage picks the direction nearest the camera's as seen from the copy
  and the fragment stage blends the two atlas frames around the copy's clip time. Normal and
  depth rebuild the surface point in the world, and the pixel goes through the same
  `lit_pixel` as every mesh (lights, shadows received, fog) with the plain
  material bound, so a card is lit like the mesh. Coverage under one half is cut; filtered
  colours are divided by coverage, so edges do not darken. One draw per crowd for all its cards,
  one 52-byte instance per card (the crowd instance layout, read differently).
- **The mid edge.** Over 10 % of `mid` past it (`CARD_FADE`), a copy draws both its mid mesh
  and its card, each keeping its share of the pixels by the same screen pattern (interleaved
  gradient noise), so together they cover each pixel once. Shares are in 255ths for both.
  The mid mesh drops its pixels after lighting, so derivatives stay defined.
- **Opt out.** A new component `CrowdFarMesh` beside a `CrowdDraw` keeps the far mesh. A new
  component, not a field, so no scene or hash changes (COMPATIBILITY.md). Until a bake's
  atlas is drawn, or when it does not fit, far copies use the far mesh as before.

## Numbers

Software renderer (lavapipe), 4 cloud cores:

- 168 far knights as cards against the same as far meshes, 320 by 180: 6.9 % of pixels differ
  by more than the reference threshold, mean 2.7 (`far_crowd_cards_look_like_the_far_meshes`;
  ANI-8 allows the far mesh 15 % and 8 against the full mesh). Draws: 1 against 15; triangles
  336 against 141,120. Eight directions measured 7.5 % with 76 by 48 cells; sixteen 6.6 % with
  52 by 32; twelve sit between at 6.9 % with 64 by 40.
- The mid edge moved past one copy in 0.2 m steps: 13.5 % of the pixels change from card to
  mesh, the largest single step 1.1 % (`the_mid_edge_does_not_pop_as_it_moves_past_a_copy`).
- 100,000 far copies, render CPU over an empty frame, both eyes: 4.84 ms (budget 6.5 ms,
  `crowd_card_budgets`), one draw and 200,000 triangles. ANI-8's 10,000 far-mesh copies
  measured 0.91 ms in the same run, now with `CrowdFarMesh` so its count holds.

## Consequences

- Four focuses: modularity (on by default, opt-out component, one call in the opaque pass),
  context (one output field, one marker component), performance (one draw and 2 triangles a
  far copy; the atlas is drawn once), graphics (lit cards, a fade at the edge instead of a pop).
- Cards are drawn from the side: a camera high over a far crowd sees side views. Far copies
  cast no shadows (as before). Cards have no mip levels, so copies much smaller than their
  cell may shimmer; the atlas has no emissive. Copies blend directions by picking the nearest,
  so a copy turning slowly steps every 30 degrees.
- The GPU time of 100,000 cards on real hardware (target under 2 ms) is an owner check.
