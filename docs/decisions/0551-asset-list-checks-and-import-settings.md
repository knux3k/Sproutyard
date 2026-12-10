# 0551: Asset list, checks and import settings

Date: 2026-12-10. Status: accepted (package AST-7). Focuses 1 (modularity: one scan module, one
settings struct), 2 (limited context: answers paged under 2 KB), 3 (performance: a large
texture is found before it ships), 4 (graphics: nearest filtering and colour space per asset).

## Context

An agent could not ask "what art does this project have, and what is wrong with it" without
opening files. Projects ship unused files, oversized textures and art without a licence
record. Loaders had no per-asset options at all.

## Decision

- Three read-only operations in `crates/engine-agent/src/asset_list.rs`: `asset_list` (kind,
  bytes, pixel size or triangles, count of users; paged, `kind` and `unused` filters),
  `asset_info` (one asset in depth, with who uses it, its settings and its own findings) and
  `asset_check` (counts per code, then a page of findings). Nothing is cached between calls.
- Checks and their stable codes: `asset.missing` (a name in a scene, prefab, animation graph or
  test that is nowhere), `asset.unused`, `asset.texture_large` (over `max_texture`, default
  2048; not raised when a sidecar's `max_size` already brings it under), `asset.texture_block`
  (a side not a multiple of 4; skipped when the sidecar says `compression: none`),
  `asset.mesh_no_normals`, `asset.sound_clips` (4 or more WAV samples at full scale; PCM and
  float WAV only), `asset.no_provenance`, `asset.bad_import`. All are warnings.
- Who uses an asset: every string in a project JSON file or script that names it, relative to
  that file's folder or to the project. Provenance: a `.provenance.json`, `.license.json` or
  `.cc0.json` for the file or its stem, or its file name in a `LICENSE.md`, `LICENSES.md`,
  `CREDITS.md` or `ATTRIBUTION.md` of its folder or any folder above.
- `project_validate` runs only the cheap checks (large texture, block size, broken sidecar:
  header reads, no decoding). Missing files in scenes are already `file.missing` there.
- Sidecar `<file>.import.json` (`engine_assets::import_settings`): `colour_space`, `max_size`,
  `filter`, `compression`, `scale`, `up_axis`, `streaming`. `load_image` applies colour space
  and size, `load_gltf` and `load_bounds` scale and up axis (baked into the vertices; refused
  with a clear error on models with skins, clips or morph targets), the renderer applies
  `filter` (sprites and images) and `compression: none` (model textures). `streaming` is
  parsed and shown only: sounds are made by the synth, no loader reads files yet.

## Consequences

A sidecar change is seen by hot reload only as a changed file of its own; the asset itself is
not re-read until it changes (pending). New files `engine-assets/src/{import_settings,
inspect}.rs`; `engine-assets` gains `serde` and `serde_json`.
