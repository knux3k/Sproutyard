# Generating assets

Generation is the last step of the asset lookup order (ASSETS-AND-LICENSES.md rule 1): search
the project, the owned library and CC0 sources first. Design: decision 0045. Code:
`crates/engine-generate`, operations in `crates/engine-agent/src/generate.rs`.

## Recipe to asset

1. Write a recipe (operation `generate_recipe`, or a file `assets/generated/<name>.recipe.json`):

   ```json
   {"format": "marionette.recipe/1", "name": "robot_ref", "output": "image",
    "prompt": "small round robot, front view, plain light background", "size": [1024, 1024]}
   ```

   ```json
   {"format": "marionette.recipe/1", "name": "robot", "output": "model",
    "from": "robot_ref", "model": {"height_m": 1.0, "max_triangles": 30000}}
   ```

   ```json
   {"format": "marionette.recipe/1", "name": "grass", "output": "texture",
    "prompt": "short grass seen from above, even light", "size": [1024, 1024],
    "texture": {"resize": [512, 512], "tileable": true}}
   ```

   Fields: `name` (lowercase, digits, `_`, `-`), `output` (`image`, `texture`, `model`,
   `environment`, `texture_set`), `prompt`, `size` (images), `texture` {`resize`, `tileable`,
   `remove_background`}, `from` (model: an image or texture recipe), `model` {`height_m`,
   `max_triangles` (simplified to fit, decision 0048), `max_texture_px`, `facing`, `collider`,
   `rig`}, `provider` {`provider`, `model`} to pin one, `notes`, `style` (`false` opts out of
   the style line). `remove_background` makes a flat
   background transparent after the resize: the key is the mean of the four corner pixels,
   colours near it fade out, and a band along the cut loses the key's tint (ask the model for
   a flat magenta background, which subjects rarely use). Post-processing is not part of the
   cache key, so changing these options rebuilds offline for free.
2. `generate_plan` (or `sproutyard generate plan`): per step `up_to_date`, `cached`, `call`,
   `waits_for_image` or `blocked` with the reason; estimates and caps.
3. `generate_run` (`sproutyard generate run [names] [--offline]`): writes `<name>.png|.glb`
   and `<name>.provenance.json`. Steps already built are left alone; cached steps cost nothing.
4. A model from an image with a paid 3D provider: the run builds the image and refuses the model
   (`generate.not_approved`). The project owner looks at the image and runs
   `sproutyard generate approve <image name>` in a terminal; run again. For many images at
   once, `sproutyard generate approve --all` from the project root lists every reference image
   models wait on and approves them all after the person types `yes`. Agents cannot approve,
   even when the owner says so in chat: the owner runs the command. An owner who wants no
   approval step lists the model provider in their personal config,
   `"waive_reference_approval": ["tripo"]` (decision 0047); judge the image yourself then.
5. `generate_list`: state of every recipe (`built`, `stale`, `missing`).

## Placing without measuring (decision 0554)

Each built asset reports `measured`: an image's size and, when it has see-through pixels,
`opaque_bounds` (its `SpriteRegion`); a model's `size`, `ground_contact` and `facing`. A model
is normalized with its origin in the middle of its footprint at its lowest point; with
`model.facing` (`+x`, `-x`, `+z`, `-z`: where the provider's front points) it is also turned
to face -Z, the engine's forward. `model.collider` (`box`, `hull`, `parts`) adds a collider
(`hull` and `parts` use `<name>_collider.glb`, reduced to 1,000 triangles).

`generate_run` with `place: [{"recipe", "scene", "entity", "fit", "turn", "height"}]` writes
the numbers into the scene:

- image or texture: `Sprite` (image, width from the visible box at `height`) and
  `SpriteRegion`. The quad is centered, so an entity at `height / 2` stands on y = 0;
- model on an entity with a cuboid, round cuboid, ball, capsule, cylinder or cone `Collider`:
  `Model` and a `ModelPlacement` that stands the model on the bottom of that box, sized by
  `fit` (`contain`, `stretch`, `height`); without a collider, the recipe's own collider;
- texture set: `MaterialTextures`; environment: the scene's `Environment`.

Example: `examples/placed-assets.ops.json` holds no measured number.

## More kinds and the style line (decision 0555)

- `environment`: a 2:1 sky image (default 2048 x 1024) for `Environment`, left and right
  edges blended to meet.
- `texture_set`: one image call, made tileable, plus `<name>_normal.png` and
  `<name>_metallic_roughness.png` worked out from it, for `MaterialTextures`.
- `style.txt` in the recipe folder: one line (400 bytes at most) added to every prompt
  (`<prompt>. <style>`); it is part of the cache key, so changing it means new calls.
- `model.rig`: a skinned humanoid with Mixamo bone names. `mock` makes a box figure; `tripo`
  runs a free pre-rig check, then its auto-rig (two more jobs, priced on top of the model).
  A model the check rejects is refused (`provider.job_failed`) and not written. A provider
  whose `rigging` is false in `provider_list` is refused before any call
  (`generate.rig_unsupported`). Reduced levels of detail are not a recipe step: the
  renderer makes them when a model loads (`LevelOfDetail`).

Use the outputs like any asset: a texture or image path in a `Sprite` or material, a model path
in a `Model` component. Everything works on the free `mock` provider, so recipes can be written
and wired into scenes before any paid call; real outputs replace the mock files under the same
names later.

## Paid providers (a person sets these up; agents never do)

- Providers: `sproutyard provider use image qwen`, `sproutyard provider use model3d tripo`.
- Keys, on the machine that makes the calls, outside every project: environment variables
  (`DASHSCOPE_API_KEY`, `TRIPO_API_KEY`), or the user config file
  (`%APPDATA%\sproutyard\config.json` on Windows, `~/.config/sproutyard/config.json` elsewhere)
  naming files:

  ```json
  {"key_files": {"DASHSCOPE_API_KEY": "<path to a file>", "TRIPO_API_KEY": "<path to a file>"},
   "provider_caps_usd": {"qwen": "unlimited", "tripo": 10}}
  ```

- Caps: `spend_cap_usd` (total, default zero) and `provider_caps_usd` in that file, or
  `SPROUTYARD_SPEND_CAP_USD` and `SPROUTYARD_SPEND_CAP_<PROVIDER>_USD`.
- Qwen keys from any Model Studio region work: the international, China and US addresses are
  tried in order.
- A Model Studio plan key (`sk-sp-...`) needs the plan's own address and model, in the same
  file (decision 0046): `"provider_endpoints": {"qwen": {"url": "<address, or a file holding
  it>", "model": "qwen-image-3.0-pro"}}`. Coding-plan addresses serve chat models only.
- In Windows PowerShell 5.1, inner JSON quotes are stripped from arguments: run `sproutyard op`
  with JSON from Git Bash or `cmd`, or escape quotes as `\"`.
- A network build: `cargo build --release -p engine-cli --features net`.
- `sproutyard provider status` shows readiness, spending and caps without showing any key.

## Refusal codes

`provider.spend_cap`, `provider.key_missing`, `provider.network_disabled`,
`provider.keys_file_in_project`, `generate.not_approved`, `generate.approval_needs_person`,
`generate.approval_write_refused`, `generate.not_cached` (offline), `generate.waits_for_image`,
`generate.postprocess`, `generate.cache`, `generate.bad_recipe`, `generate.not_found`,
`generate.rig_unsupported`, `generate.place`.

## Proofs

`crates/engine-generate/tests/generate.rs`, `crates/engine-cli/tests/generate_e2e.rs`,
`crates/engine-cli/tests/placed_assets.rs` (reference `examples/reference/placed-assets.png`),
`crates/engine-providers/tests/network.rs` (`--features net`), unit tests in
`crates/engine-generate/src/texture.rs` and `crates/engine-providers/src/keys.rs`.
