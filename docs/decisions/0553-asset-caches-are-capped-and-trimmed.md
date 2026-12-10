# 0553: Asset caches are capped, trimmed after a scene change, and counted

Status: accepted

## Context

The renderer's model cache only grew: a window that went from scene to scene kept every model
it ever drew on the GPU. `Renderer::trim` existed (decision 0032) but no loop called it, and
nothing reported how much the cache held.

## Choice

- When a scene change has loaded (decision 0552), the window trims the cache to what the new
  scene's first frame draws: models, sprite and UI images. What it draws later loads again,
  streamed, when it is first drawn.
- The model cache has a byte cap, `MODEL_CACHE_CAP` (2 GiB) by default, `set_model_cap` to
  change it. After each prepared frame, past the cap, models no frame drew for the longest go
  first; a model the current frame draws, and a game mesh (`mesh:<name>`, uploaded once per
  version), are never dropped, so one frame can exceed the cap.
- `Renderer::asset_bytes` counts models (vertex, index and texture data, all mip levels) and
  sprite and UI textures; `observe_stats` reports it as `asset_bytes` for a session that drew.
- The other process-wide caches were already bounded by count (generated images 8, convex
  splits 16); sounds live in the world and go with it.

## Consequences

Memory is flat over ten changes between a light and a heavy scene: the same bytes, cached
assets and GPU objects on every return, no growth in resident memory
(`engine-render/tests/scene_loading.rs`). A cap by bytes, not count, so one large model
counts for what it holds.
