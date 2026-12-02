# 0540: Asset hot reload

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance), 4 (graphics).

## Context

Only scripts (`script_reload`) and jobs (`jobs_reload`) reloaded in a running game. A changed
texture, model, sound, font, action map or shader file needed a restart (roadmap AST-1).
Copies of a file live in two places: in the world (animation rigs, colliders built from a
model, the panel font, the action map) and in hosts outside it (the renderer's GPU textures
and meshes, the sound player's decoded sounds).

## Decision

- Core gets `AssetChanges` (scene-relative paths) and a defaulted `Module::reload_assets`
  hook. `Sim::reload_assets` calls every module, then puts an `AssetReloads` batch in the
  world: an unregistered resource (never saved, hashed or restored) with a process-wide
  generation number. Modules that read files implement the hook: anim (rigs), physics
  (`TriMesh` and `ConvexHull` colliders of a model file), input (action map), ui3d (font).
- Hosts follow the batch the way they follow `WindowControl`: `extract` copies it into
  `FrameData::asset_reloads`; the renderer replaces models, sprite and UI textures, the
  environment image, `.wgsl` game shaders and their textures once per new generation, and
  recaptures reflection probes; the sound player decodes changed sounds again. No call path
  from the host to the renderer was added, so the window loop, the editor and a session's
  renderer all follow it the same way.
- Every copy is replaced only after the new file decoded. The operation also decodes images,
  models and sounds itself first and leaves failures out of the batch, so a broken file keeps
  its old version everywhere and is reported once (code `agent.asset_reload`).
- "What changed" is a scan of the scene folder by size and modified time (at most 20,000
  files; scenes, scripts, recordings and tests are left out, they reload their own way).
  The baseline is a scan when the session (or the watch) starts, not a time: a copy can
  keep its source's modified time (Windows does). New files count as changed. No file-system notification crate:
  a scan is simple, portable and needs no new dependency.
- `assets_reload` (operation) and `--watch` on `marionette run` and `marionette edit` (a scan
  about once a second) both call the same function. Packaged games never set `--watch`.
- `.gltf` files read buffers and images by relative path: any changed file that is not a
  model reloads every `.gltf` model, instead of tracking what each one reads.

## Consequences

- Images, sounds and shaders never change the state hash. A model with a collider, a rig, a
  font or an action map changes what later ticks compute, like an edit; a replay made before
  the reload does not include it.
- The operation decodes images, models and sounds twice (check, then the renderer): accepted
  for a development tool.
- Proof: `crates/marionette-cli/tests/asset_reload.rs`; stability mode `agent-asset-reload`
  (reload after every step, screenshot where there is a GPU, memory flat).
