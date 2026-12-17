# 0763: Crowd copies stand on their up; image cards seen from above

Date: 2026-12-17. Status: accepted. Package ANI-11 (round-worlds.md).

## Context

A game's round-world scale spike drew 2,000 crowd rows at about 3.9 million triangles in every
view: the image cards (decision 0469) did not engage. On the engine's scale world with the CC0
knight drawn, the far mesh gives the same count (4.3 million) and cards give under 90,000, so
cards do engage whenever the bake has an atlas; a bake without one falls back to the far mesh
in silence. Two more faults showed on a round world: every copy stood on world +Y and turned
about it (40 degrees from the pole the crowd leaned 40 degrees), and a card seen from high
above was a level picture on a quad standing upright, a thin line from overhead.

## Decision

- **Up.** `CrowdCopy` gains `up` (zero: +Y), not in scene files (`#[reflect(ignore)]`, so old
  files load unchanged). `engine_core::spatial::up_frame(up)` is the shortest turn from +Y onto
  it (identity at +Y, so flat crowds draw bit for bit as before; a half turn about +X straight
  down); yaw turns about it. The instance carries it as 16-bit signed normalized x, y, z (52 to
  60 bytes). The navigation crowd hook sets `up` on round surfaces to the way out from the
  centre and the yaw from the velocity in that tangent plane; flat surfaces are unchanged.
- **Cards from above.** The atlas gains a high sheet: the same frames and directions seen from
  35 and 70 degrees above the copy's level. To draw one the copy is stood on an up tilted
  toward the cell's camera, scaled and moved so its posed vertices, over every turn about up,
  fit the level cell box (`CardAtlas::tilt`, worked out from the vertices, not the bounding
  cylinder: a sword held out at the waist does not reach the feet; the cylinder halved the
  knight). A card faces the camera and leans back with it about the copy's up, picks the
  nearest elevation and direction, and rebuilds the lit surface point in that cell's frame.
  Below the copy's level it stays upright.
- **Sizes.** High cells are as large as level cells: half-size ones were measured to blur the
  knight seen from a hill to a third of the level card's pixels. The level sheet keeps its
  16 MiB limit and layout (level cards are unchanged); the high sheet is twice that, so a bake
  takes at most 48 MiB (the knight 45 MiB). A bake whose cells do not fit at 16 pixels gets 4,
  2, then 1 frame per looping clip before it goes without.
- **Saying so.** `card_atlas` returns why a bake has no atlas (`CardMiss`); `anim_bake_crowd`
  reports it as `no_cards` and `frames_per_clip` beside `cards`; the renderer warns
  `render.crowd_cards` while a crowd that wants cards draws the far mesh.

## Alternatives

- More elevation rows: five rows (0 to 80 by 20) measured the same as three against the meshes.
- Half-size high cells (1.5x memory instead of 3x): blurred, as above.
- Up from the nearest `RoundWorld` worked out by the renderer: would bend copies of flat areas
  that stand near a planet; the hook knows the surface.

## Measured (lavapipe)

Round scale crowd 40 degrees from the pole, 2,000 knights: from a hill 88,736 triangles with
cards against 4,346,736 with the far mesh; from above 58,528 against 4,316,528. Knights from
35 and 65 degrees, cards against far meshes: 15.9 % and 8.4 % of pixels differ (level cards
only: 25.3 % and 15.7 %; level view: 7.6 %).
