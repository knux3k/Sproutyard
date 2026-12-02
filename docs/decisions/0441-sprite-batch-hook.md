# 0441: Modules draw sprite batches through a hook, merged into the sprite pass

Date: 2026-12-02. Status: accepted. Package TWO-1.

## Context

Modules could already draw models in bulk (`BulkDrawHooks`) and world-space quads
(`QuadDrawHooks`, drawn after sprites, for text and panels). A tile map needs sprites that
sort with entity sprites by layer: a floor below the player, a canopy above. Neither hook
does that, and building one entity per tile is what tile maps replace.

## Decision

- Core gains `SpriteBatch { image, layer, order, bounds, vertices }`, the hook type
  `SpriteDrawHook` and the resource `SpriteDrawHooks` (registered in a module's `init`, like
  the other hooks; not simulation state). `vertices` is an `Arc<[QuadVertex]>` (four corners
  per quad, world space, UVs 0 to 1), so a module keeps built batches and each frame takes a
  reference count, not a copy.
- Extraction calls the hooks into `FrameData::sprite_batches`, sorted by `(layer, order)`.
- The renderer's sprite vertex list moves to its own file (`spritebatch.rs`) and merges the
  two sorted lists: layer, then order (an entity's scene id for sprites), a sprite before a
  batch on a tie. Consecutive quads with one image stay one draw call, as before. A batch
  whose bounding sphere is outside every view's frustum is skipped (conservative, so no
  pixel changes).
- Entity sprites build their vertices exactly as before, so every existing sprite image is
  unchanged.

## Alternatives

- `QuadDrawHooks`: drawn after all sprites, so tiles could not sit under a character.
- Culling in the hook: extraction does not know the views' aspect ratios.

## Consequences

- Any module can draw many sprites from its own data (tile maps now; particles or crowds of
  sprites later) at the cost of one sorted merge per frame.
