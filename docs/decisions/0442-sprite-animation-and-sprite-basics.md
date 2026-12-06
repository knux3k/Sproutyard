# 0442: Sprite animation, flip, anchor, sort by Y and nine-slice as optional components

Date: 2026-12-06. Status: accepted. Package TWO-2.

## Context

A 2D character was a still `Sprite`, optionally cut from an atlas by `SpriteRegion`.
Animating it meant a script writing `SpriteRegion` every few ticks; flipping, a pivot other
than the centre, top-down depth order and nine-slice panels did not exist. `Sprite` cannot
gain fields (every scene with a sprite would hash differently).

## Decision

- `SpriteAnim { frames, clips, clip, start_tick, speed, looping }` (core `sprite.rs`).
  `frames` are atlas rectangles with a length in ticks; `clips` name a run of frames
  (`from`, `count`). The system `sprite::animate` (Logic stage, after tweens) computes the
  frame from game time alone (`(game_tick - start_tick) * speed`, floored): nothing
  accumulates, so a restored world continues exactly. It writes `SpriteRegion` (inserting it
  when missing) only when the value changes. A clip that does not loop holds its last frame
  and logs `sprite_anim_done` (detail `{ clip }`) on the tick it reaches its end, found by
  comparing this tick with the one before, so no flag is stored. The component's check
  refuses a `clip` that names none of `clips` (a script's `set` throws), so the system never
  meets one; if it did, it would leave the region as it is.
- Scripts: `entity.playSprite(clip, { speed, looping, restart })` sets `clip` and
  `start_tick` (prelude code over `set`): a new clip starts now; the clip already playing
  goes on unless `restart`.
- Presentation-only components, read at extraction, never by a system:
  `SpriteFlip { x, y }` swaps texture coordinates; `SpriteAnchor { x, y }` puts the
  entity's position at that fraction of the quad (0, 0 bottom left; default centre);
  `SpriteSort { by_y }` draws the entity after the plain sprites and batches of its layer,
  lower Y on top (a stable sort: layer, sorted or not, Y descending, scene id); `SpriteSlice { left, right, top, bottom, pixels_per_unit }` keeps the
  borders (image pixels, drawn at `pixels_per_unit` image pixels per world unit) and
  stretches the middle, shrinking the borders evenly when the quad is smaller than them.
  UI-3 reuses `SpriteSlice` for `UiImage`.
- Without any of them (and without `PixelArt`) the vertex list is built by the same code as
  before: every existing sprite image and hash is unchanged. With them, a sprite is up to
  nine quads from a fixed array (no allocation per sprite).

## Alternatives

- Fields on `Sprite`: changes every hash with a sprite.
- A per-entity frame counter advanced each tick: accumulates and drifts under time control;
  the game-time formula matches `Tweens` (0352).
- Sorting by Y through the batch order key: tile batches have no Y; a by-Y sprite above
  every batch of its layer is what top-down games want (floor in the layer below).

## Consequences

- Focus 1: all optional; the renderer learns no game concept. Focus 2: a walking character
  is one component of a few rows. Focus 3: one query per tick in a world without
  `SpriteAnim`; a write only when the frame changes. Focus 4: crisp flipped and sliced art.
