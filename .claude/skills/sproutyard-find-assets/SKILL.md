---
name: sproutyard-find-assets
description: Find a model, texture, sound or prefab in the required order (project, owned library, CC0 pool, online CC0, generation last), license intact. Use when a scene needs art or audio, importing a package the user owns, or adding to the CC0 pool.
---

# Find and import an asset

The order is a rule, not a suggestion: stop at the first step that has an acceptable result.

1. Project files. 2. The user's owned library. 3. The CC0 pool. 4. Online CC0 libraries.
5. Generation (skill `sproutyard-generate-assets`).

## Search

`sproutyard op asset_search '{"query": "wooden crate", "kind": "model"}' --json` walks the
steps in order and stops at the first with results (`found_in`). Add `"online": true` to
include step 4. `kind` is texture, model, material, sound, font, icon (UI icon sets), prompt (key and pad prompt images) or other.

## Use what it found

| Found in | Next |
| --- | --- |
| project | use the path in a `Model`, `Sprite` or `AudioSource` component |
| owned library | `library_get` for the record; prefabs go in with `prefab_instantiate`, which copies the files beside the scene |
| CC0 pool | `pool_fetch` with the id copies it into the project and returns the main file path |
| online | `pool_ingest` downloads it into the pool with source and proof, then `pool_fetch` |

## What the project has, and what is wrong with it

`asset_list` pages the project's textures, models, sounds and fonts (size on disk, pixel size
or triangles, how many files use each; `kind`, `unused`); `asset_info` goes deep on one path;
`asset_check` reports `asset.missing`, `asset.unused`, `asset.texture_large`,
`asset.texture_block`, `asset.mesh_no_normals`, `asset.sound_clips`, `asset.no_provenance` and
`asset.bad_import`. `project_validate` runs the cheap ones. A file `<asset>.import.json` sets
`colour_space`, `max_size`, `filter`, `compression`, `scale`, `up_axis` or `streaming` for
that asset (docs/ai/ASSETS-AND-LICENSES.md has the table). A CAD model loads from its STEP
file directly, `models/shed.step` or one stage `models/shed.step#4_roof` (docs/ai/CAD.md).

`bench.md`: measure one model (`asset_stats`), look at it alone (`asset_view`, `sproutyard
view`), compare two versions (`asset_compare`) and record a verdict (`asset_verdict`).

## Importing what the user owns

`library_import` takes a Unity package, a Unity or Unreal project folder, or plain files.
Run it with `"dry_run": true` first and read `refused` and `skipped`.

- Every pack needs a license declaration file written by a person. Never write one, and
  never edit one. If it is missing, tell the user which pack needs it and stop on that pack.
- Content published by an engine vendor, sample content, and any license that limits use to
  one engine is refused with no override. `license_check_text` checks pasted license text;
  finding nothing never grants permission.
- Owned assets are private: they never go to the CC0 pool (`pool_admission_check` enforces it).

## Adding to the CC0 pool

Only CC0 assets with proof: made for the project (`pool_add` with origin `made`) or from a
known CC0 library. Run `pool_add` with `"dry_run": true` first, then `pool_verify`.
`pool_coverage` names the thinnest categories to fill first.
Generated assets are refused unless a person wrote a CC0 dedication; never write one.

## Changing a file while the game runs

In a live session, `assets_reload` with `session` re-reads every asset file under the scene
folder that changed on disk (or the `paths` given) and replaces it everywhere: GPU copies,
colliders built from a model, rigs, fonts, action maps, `.wgsl` shaders. World state is
kept. A file that fails is listed in `failed` and its old version stays in use. In a window:
`sproutyard run <scene> --watch` or `sproutyard edit <scene> --watch`.

## Wrong color, right shape

`recolor_asset` recolors a PNG, `.gltf` or `.glb` for free (hue, saturation, value, one
color, exact swaps), so placeholders and CC0 art can match the idea. See `recolor.md`.
