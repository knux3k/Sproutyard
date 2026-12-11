# 0564: Asset bench: measure, view and compare a model

Date: 2026-12-11. Status: accepted (package AST-16). Focuses 1 (modularity: one studio scene
built from scene components, shared by operations and the window), 2 (limited context:
answers under 2 KB, pictures go to files, schema types without doc comments), 3 (performance:
draws, levels and GPU bytes are known before a model ships), 4 (graphics: a model is seen
alone, in every debug view, before it is placed).

## Context

An agent that made or imported a model could not look at it without building a scene, could
not say how it differs from the version before, and `asset_info` gave counts, not a look.

## Decision

- `engine_assets::model_detail` reads a glTF's structure and vertex buffers (no image
  decoding) into parts, materials, image header sizes, missing image files, skins, joints and
  clips. A triangle is flipped when its winding normal points against the sum of its vertex
  normals. Authored detail levels are node or mesh names ending in `_LOD<n>` (also `-`, `.`,
  space before `LOD`).
- `asset_stats` (in `crates/engine-agent/src/asset_bench.rs`) measures from it: levels are the
  authored ones, else the ones the renderer makes (`engine_render::cull::reduced_levels`);
  draws are parts; GPU bytes are vertices at `MODEL_VERTEX_BYTES`, indices (levels included)
  and textures as RGBA8 with mips. Finding codes: `asset.normals_flipped` (at least 1 in 200
  triangles), `asset.texture_missing`, `asset.lod_heavier`, `asset.size_unusual` (over 100 m
  or under 1 cm). A model ten times too large is not guessed at: the picture shows it.
- `asset_view` (in `asset_view.rs`) loads a scratch scene from components only: one camera,
  one sun, ambient light, a `primitive:plane` ground with the built-in checker at
  `WorldTiling` 8 m (1 m squares), an orange 1 m bar, and the model. The camera frames the
  bounds (35 degree view), so a model fills the shot whatever its size and the grid gives the
  size. Shots front (+Z), side (+X), top (front down the picture), three-quarter, an
  eight-turn turntable at 20 degrees, and a sheet (named shots, then the turntable, 4 wide).
  Modes: lit; unlit, normals and wireframe are the renderer's debug views (decision 0420;
  wireframe is edges over the dimmed base colour, not over the lit picture); vertex colours are
  a white `Material` and `builtin:white` texture under the base colour view; the UV checker is
  `builtin:checker` in `MaterialTextures`. A detail level is the file's `file#@n#only` pieces
  (decision 0548) when authored, else `LevelOfDetail` with limits above any screen size.
- `asset_compare` measures both and lists changes under `compare.*` codes in a fixed order
  (bounds with a 1e-4 relative tolerance, the rest as text; made level 0 is not repeated after
  `compare.triangles`), and draws the four named shots of both in one shared frame, writing
  the absolute difference times four per shot.
- `sproutyard view` (`crates/engine-cli/src/view.rs`, feature `editor`) is a window over
  `asset_view::Viewer`, which holds everything but the window, so tests drive it with
  scripted keys. It reloads the file through `assets_reload` when its size or time changes.
  `asset_view_control` talks to it through `.sproutyard/view/control.json` (requests with a
  number) and `.sproutyard/view/window.json` (what it shows, written at least once a second):
  works across processes, from the CLI or the MCP server, with nothing to connect.

## Consequences

The editor gets no panel. Skinned models are drawn in their rest pose; a pose sheet of a clip
is not built. Pictures depend on the device's rasterizer, so the pinned sheet is compared
within the reference tolerance (decision 0006), not by hash.
