# Roadmap: how the picture looks (REN)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Frame delivery and frame cost are in [frame.md](frame.md). Decision
numbers for this area: 0380 to 0409 (spare: none; REN-14 took the last, and REN-15 and
REN-16 hold numbers lent by PLT, decision 0334). REN-17 on: [rendering-2.md](rendering-2.md).

## Area rules

- Focus 4 (FOCUSES.md): the renderer must look good, at the budgets of focus 3. Every look is
  opt-in through scene data (decision 0063): a scene without the new component or resource
  draws the same pixels, and no existing reference image under `examples/reference/` changes.
- A visual change adds a reference image and names it in its `Proof` line, with the cost
  of the feature in milliseconds at 1920 by 1080 and where that was measured.
  Software-renderer numbers are not hardware numbers: say so in your `Unchecked` line and
  end your status line with `OWN-1 pending` ([owner.md](owner.md)).
- The renderer reads `FrameData` (`crates/engine-render/src/extract.rs`) and nothing else
  from the world. A new look adds a field there in `extract`, then draws it. A new pass is
  its own file under `crates/engine-render/src/renderer/` with `prepare` and `draw`, and
  one line in the pass list at the end of `renderer.rs` (decision 0405).
- Shaders are WGSL in `crates/engine-render/src/shaders/`. A feature that is off must
  cost nothing: select a pipeline variant (`crates/engine-render/src/renderer/variants.rs`)
  instead of branching per pixel where it matters.
- Features must work in mono, in stereo (`crates/engine-render/src/renderer/multiview.rs`)
  and with `RenderScale`; say so if one is not covered.
- No upscaler from a GPU vendor's closed library (the owner ruled that out). Use what wgpu
  offers on every backend; a feature that needs an optional GPU capability keeps a fallback.
- The window loop and editor are being changed by the editor workstream (decisions 0130 to
  0139): before editing `crates/engine-render/src/window.rs` or `gpu.rs`, check its open
  pull requests.
- REN-0 went first. Rendering packages now run side by side: they meet only in the pass list
  in `renderer.rs`, one line each.

## REN-0 One file per pass

- Status (REN-0): done 2026-12-02, PR 153, level usable
- Proof (REN-0): every render crate GPU test and reference image passes on lavapipe (cloud,
  4 cores); perf_suite quick on main and branch: `outputs_identical: true`, the 7 render image
  hashes equal, record time within noise; largest render file 754 lines (was 4,347); unit
  test `a_pass_is_one_file_and_one_line_in_the_list` (test-only pass); drift hash unchanged.
- Unchecked (REN-0): frame times in a headset (one desktop GPU since OWN-1, proofs/hardware-gpu.md).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: rendering packages in parallel, FRM-7.
- Decisions: 0405.
- Touches: `crates/engine-render/src/renderer.rs` and new files beside
  `crates/engine-render/src/renderer/variants.rs`. Collides with: every open rendering
  pull request (ask them to merge or wait first).

**Why.** One file of 4,267 lines holds set-up, asset caches and every pass. Each package on
this page adds a pass or changes one, so in parallel they would all conflict there.

**Build.** Move each pass (shadow maps, depth prepass, opaque, sky, see-through, particles,
sprites, UI, post chain, read-back) into its own file with the same two entry points
(prepare and draw). Shared targets and layouts move into one plain struct. Pass order is
one short list of calls in one place: plain function calls, no trait objects
(CODE-RULES.md). Asset caches move out too. Nothing else changes.

**Done when.** Every reference image and every image hash in `perf_suite` is identical;
frame times are within noise on the software GPU (hardware check: `OWN-1 pending`); no file
in the render crate is over 1,500 lines; adding a pass touches its own file and one line
of the list (shown by a small test pass behind a test-only flag).

## REN-1 Many lights

- Status (REN-1): done 2026-12-03, PR 174, level usable
- Proof (REN-1): `examples/many-lights.scene.json` (256 colored lamps, 5 shadow lamps over the
  map budget) has reference `many-lights.png`; tests `many_lights` (each lamp lit in its color,
  clustered = uniform path pixel for pixel, half render scale, both eyes in one pass); every
  older reference image byte-identical to main; drift hash unchanged. Software GPU (cloud,
  4 cores), 1920x1080, `bench` p50: 16 lamps 51.0 ms vs 49.9 ms on main (noise), 64 lamps
  45 ms, 256 lamps 55 ms; light binning 0.03 to 0.08 ms record time.
- Unchecked (REN-1): headset frame times (desktop GPU: OWN-1); game shaders' `local_light_diffuse`
  with more than 16 lamps (shares the tested code, no own test).
- Tier: Opus. Size: L. Wave: 1.
- Needs: none. Unlocks: REN-7, night and indoor scenes.
- Decisions: 0380, 0381, 0382.
- Touches: `crates/engine-render/src/renderer.rs`, `crates/engine-render/src/extract.rs`,
  `crates/engine-render/src/shaders/pbr.wgsl`, a new file for light lists.

**Why.** The renderer uses the first 16 point and spot lights by entity id
(`MAX_LOCAL_LIGHTS`). A street, a dungeon with torches or a ship interior passes that at
once, and which lights win is an accident of ids.

**Build.**
1. Lights binned into view-space clusters (a grid across the screen and through depth),
   one list per cluster, read by the lit pass. Lights are culled by `range` and cone first.
2. Scenes with 16 or fewer local lights keep their reference images within tolerance; if
   the cluster path cannot do that, keep the old path for them and say so.
3. Which lights cast shadows: nearest and brightest first, a stable order, at most
   `MAX_LOCAL_SHADOW_LAYERS` maps; lights fade their shadow in and out instead of popping.
4. A soft cap with a reported count when a scene exceeds what one cluster can hold.

**Done when.** A scene with 256 lights draws with every light visible in a reference image;
the cost with 16 lights is within 5% of today's on the same machine; cost for 64 and 256
lights is recorded; stereo and `RenderScale` are covered; the `PointLight` description no
longer says "first 16"; the skill `sproutyard-light-scene` is updated.

## REN-2 Edge quality

- Status (REN-2): done 2026-12-06, PR 245, level usable, OWN-1 pending
- Proof (REN-2): `tests/edges.rs` (references edges-plain, -cutouts, -specular, -1x, -post;
  neutral and idle options same pixels; stereo, render scale) and `edges` in `render.rs`;
  test patterns: FXAA 2.7x (block) and 2.2x (fence) fewer hard edge steps at 1x, `cutouts`
  2.1x fewer at 4x, `specular` 7.8x less flicker; old references pixel-identical to main;
  stability `render-3d-edges`; drift hash unchanged. 1080p p50, lavapipe, 4 cores: 4x 84-90
  ms, `cutouts` and `specular` within noise; 1x 49 ms, `post` +17.
- Unchecked (REN-2): hardware GPU and headset cost and look; a real window; skinned game
  shaders and one-pass stereo game shaders keep the hard cut.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0383, 0384.
- Touches: pipeline creation in the renderer and
  `crates/engine-render/src/renderer/game_shader.rs`, `crates/engine-render/src/post.rs`.

**Today.** 4x multisampling is on by default. `alpha_to_coverage_enabled` is false
everywhere, so cut-out edges (leaves, fences, hair) are jagged. No post-process
anti-aliasing exists for when multisampling is off, and bright thin highlights shimmer.

**Build.** Alpha-to-coverage for cut-out materials under multisampling; a resource
`AntiAliasing { post }` adding one image-based pass (pick one, record why) for 1x runs; a
roughness clamp from normal variance to calm specular shimmer. Temporal methods wait for
motion vectors (listed under "Later").

**Done when.** A foliage scene has reference images with and without each option; edge
steps on a test pattern fall by a stated factor; costs recorded; RENDER-COST.md updated.

## REN-3 Model material completeness

- Status (REN-3): done 2026-12-06, PR 207, level usable
- Proof (REN-3): `cargo test -p engine-render --test model_materials` (decision 0385): a lit pixel each for occlusion (full, half, direct light untouched), transform (offset, scale, quarter turn), unlit, `COLOR_0`, `TEXCOORD_1`, and loader notes; every engine-render test with SPROUTYARD_REQUIRE_GPU=1 green, sample models and references unchanged; cloud container, Mesa software Vulkan.
- Unchecked (REN-3): GPUs other than one desktop GPU (OWN-1 timed 1920 by 1080; features off set no bit; on, one uniform branch per draw as 0401); textures on two UV sets in one material (the other set's texture is left out with a note); transforms on normal or occlusion textures alone.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0385.
- Touches: `crates/engine-assets/src/lib.rs` (`load_gltf`, `MaterialData`), the lit shader.

**Today.** `MaterialData` carries base colour, metallic-roughness, normal and emissive
textures, alpha mode and sidedness. The glTF occlusion texture is not read, and the only
extension enabled is emissive strength.

**Build.** Read and apply the occlusion texture (on ambient and environment light only);
texture transforms; unlit materials; vertex colours; a second UV set where the file uses
one. Each with a pixel test on a small model made for the test (decision 0273 style).

**Done when.** Tests pin a lit pixel per feature; the sample models in
`examples/assets/` draw unchanged; imported models that use these features stop logging
"ignored" notes.

## REN-4 Ambient occlusion on screen

- Status (REN-4): done 2026-12-10, PR 323, level usable, OWN-1 pending
- Proof (REN-4): `tests/ambient_occlusion.rs` (references ao-room-corner, ao-contact; off and
  intensity 0 same pixels at 1x and 4x; test pattern: no change on the wall behind a block at
  every quality, foot of the block 36 to 43 levels darker, open floor unchanged; two eyes, 1x,
  render scale) and `ambient-occlusion` in `render.rs`; stability `render-3d-ambient-occlusion`;
  old references unchanged; drift hash unchanged. 1080p p50, lavapipe, 4 cores, 4x: 100-103
  ms off, Low +48, Medium +67, High +83.
- Unchecked (REN-4): hardware GPU and headset cost; one-pass stereo (steps aside); crowds and
  moving game-shader vertices neither cast nor receive it.
- Tier: Opus. Size: M. Wave: 2.
- Needs: none.
- Decisions: 0386, 0387.
- Touches: a new pass file, the depth prepass (`draw_prepass`).

**Build.** Resource `AmbientOcclusion { radius, intensity, quality }`: occlusion from the
depth buffer at reduced resolution, blurred with edge awareness, applied to ambient and
environment light only. Works with multisampling and in stereo.

**Done when.** Reference images of a room corner and of contact under props; cost recorded
at three quality levels; no halos on a pinned test pattern.

## REN-5 Post effects

- Status (REN-5): done 2026-12-06, PR 209, level usable
- Proof (REN-5): `tests/post_effects.rs` (a reference per effect, neutral = same pixels,
  near-neutral within 1 level, auto exposure speed, grain by game time, diagnostics, stereo,
  render scale) and `post-effects` in `render.rs`; old references byte-identical to main;
  stability `render-3d-post-effects`; drift hash unchanged. 1080p p50, lavapipe, 4 cores:
  looks 173 ms, all effects +70 (sharpen +20, grading +12, post shader +12, vignette ~0).
- Unchecked (REN-5): a worn headset (desktop GPU cost and long soak: OWN-1); a real window.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: A11Y-2 (filters), SHP-1 (brightness setting).
- Decisions: 0388, 0389.
- Touches: `crates/engine-render/src/post.rs`, `crates/engine-render/src/shaders/post.wgsl`,
  core resources.

**Today.** `Bloom` and `ToneMapping { exposure }` only.

**Build.** One optional resource per effect, combined in a fixed, documented order in as
few passes as possible: `ColorGrading` (exposure, contrast, saturation, temperature, tint,
and an optional lookup image), `Vignette`, `FilmGrain`, `ChromaticAberration`, `Sharpen`,
`AutoExposure` (from average scene brightness, with speed limits), and `PostShader` (a
game's WGSL pass with scene colour and depth as inputs, following the game shader rules in
SHADERS.md). UI is never affected.

**Done when.** One reference image per effect and one with all; the neutral setting of each
gives the same pixels as leaving it out; total cost recorded; `sproutyard-light-scene`
lists them.

## REN-6 Depth of field

- Status (REN-6): done 2026-12-10, PR 344, level usable, OWN-1 pending
- Proof (REN-6): `tests/depth_of_field.rs` (ref depth-of-field, far wall detail 21.0M to
  1.9M, subject within 15%; off, aperture 0, max_blur 0 same pixels at 1x and 4x; focused
  block before a far wall: wall and block change at most 1 level; blurred near block lifts
  the wall beside it; two eyes, render scale, pass-through post shader same pixels, bloom);
  stability `render-3d-depth-of-field`; old references unchanged; drift hash unchanged.
  1080p p50, lavapipe, 4 cores, 4x: 80-88 ms off, 192-197 on (gather 58).
- Unchecked (REN-6): hardware GPU and headset cost; one-pass stereo (steps aside); probe
  captures draw without it.
- Tier: Opus. Size: M. Wave: 2.
- Needs: REN-5.
- Decisions: 0390.
- Touches: a new pass file.

**Build.** Resource `DepthOfField { focus_distance, aperture, max_blur }` with separate near
and far blur and no bleeding of sharp foreground into blurred background.

**Done when.** Reference image with a focused subject between blurred planes; cost recorded.

## REN-7 Decals

- Status (REN-7): done 2026-12-10, PR 338, level usable, OWN-1 pending
- Proof (REN-7): `tests/decals.rs` (refs `decals`, `decals-wall-200`: 200 drawn, none
  dropped; a `RefuseDecals` top equals the no-decal pixel; half scale; one-pass stereo equals
  two passes); unit tests in `decals.rs`, `light_lists.rs`, core `decal.rs`; every older
  render test and reference unchanged; stability `render-3d-decals`. 1920x1080 `bench`
  p50, lavapipe 4 cores, release: wall 48-50 ms, 64 decals 57-62, 512 decals 106-119.
- Unchecked (REN-7): hardware GPU cost (OWN-1); the ray tracing variant's bindings (no ray
  queries on lavapipe); decal images are not replaced by an asset reload.
- Tier: Opus. Size: M. Wave: 2.
- Needs: REN-1 (clusters carry the decal lists).
- Decisions: 0391, 0392.
- Touches: the lit shader, light list code, a core component.

**Why.** Marks on the world (bullet holes, scorch, paint, road lines) and soft blob shadows
under characters where real shadows are off (gap G9).

**Build.** Component `Decal { image, size, depth, opacity, fade_seconds }`: a box projected
onto opaque surfaces, binned like lights, changing base colour and optionally normal and
roughness, from an atlas with a stated cap.

**Done when.** A wall with 200 decals in a reference image; decals do not land on entities
marked to refuse them; cost recorded for 64 and 512.

## REN-8 Sky, atmosphere and time of day

- Status (REN-8): done 2026-12-06, PR 232, level usable
- Proof (REN-8): `tests/sky.rs` (sky-dawn/noon/dusk/night and sky-shader references, at most
  3 re-filter steps a frame through a 24 s day, stereo equals mono, broken shader is a
  diagnostic); core `sky::tests` pins the light direction at 9:00, 30 N; old references and
  drift hash unchanged; stability `render-3d-sky-day` (7200 frames) and
  `render-3d-sky-shader`. 1080p p50, lavapipe, release: 76 ms without `Sky`, 101 ms with,
  sun moving or not (re-filter +0.07 ms CPU).
- Unchecked (REN-8): a few slow frames with `sky-day` on a desktop GPU (p99 3.6 ms, p50 0.56; OWN-1); `RenderScale` with a sky.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0393, 0394.
- Touches: `crates/engine-render/src/environment.rs`, core resources, a small system.

**Today.** The background is the camera's clear colour or an `Environment` image; `SkyLight`
is two colours. There is no sky that changes, and a game cannot draw its own.

**Build.**
1. Resource `Sky`: a gradient, a physically based atmosphere (sun disc, horizon haze,
   stars when dark), or a game's WGSL sky shader run in the background pass.
2. Resource `TimeOfDay { hours, day_length_seconds, latitude }` with a system that turns
   and colours the sun light and feeds the sky. It is simulation state.
3. Environment light follows the sky: re-filter when the sun has moved by a set angle, with
   a per-frame work cap.

**Done when.** Reference images at dawn, noon, dusk and night; the sun light direction at a
given hour is pinned by a test; re-filtering never exceeds its cap in a day-cycle stability
mode; a game sky shader example.

## REN-9 See-through surfaces

- Status (REN-9): done 2026-12-11, PR 360, level usable
- Proof (REN-9): `tests/see_through.rs` (references `see-through`, `see-through-crossing`; neutral
  settings equal plain alpha at 1x, with fog and bloom; order-free crossing; stereo, scale) and
  lib test `copies_exist_only_while_a_frame_reads_the_scene` (unused: no images, same draws and
  pixels); stability `render-3d-see-through(-crossing)`. 1080p p50, lavapipe: copies +15.9 ms
  at 4x, +8.1 ms at 1x, of which the depth copy 2.0-2.4 ms (software, not hardware).
- Unchecked (REN-9): OWN-1 of 2026-12-11: copies 0.14 ms (1080p), 0.27 ms (headset) on the desktop GPU; a worn headset (OWN-3); skinned and game-shader glass keep
  plain alpha; cut-outs and crowds are not in the depth copy; crossing edges single-sampled.
- Tier: Opus. Size: M. Wave: 2.
- Needs: none. Unlocks: WLD-5, REN-13 soft particles.
- Decisions: 0395, 0396.
- Touches: the renderer's blended phase, a new file.

**Today.** Blended materials draw after opaque ones, back to front, with plain alpha.

**Build.** Copies of scene colour and depth after the opaque phase; refraction and rough
transmission for glass; depth fade where a blended surface meets geometry; an optional
order-independent blend for crossing surfaces; fog applied correctly to blended surfaces.

**Done when.** Reference images of glass over a scene and of two crossing panes; cost of
the copies recorded and zero when nothing uses them.

## REN-10 Fog with height

- Status (REN-10): done 2026-12-06, PR 216, level usable
- Proof (REN-10): `tests/fog_height.rs` (needs `Fog`, thins above base, sun tint also under
  bloom, particles only with `FogHeight`) and `fog-valley` in `render.rs`; old references
  unchanged; stability `render-3d-fog-valley`. 1080p p50, lavapipe: valley 125-129 ms
  without `FogHeight`, 139-148 ms with (software, not hardware).
- Unchecked (REN-10): a worn headset (desktop GPU cost and long soak: OWN-1); sprites and world quads are
  not fogged (decision 0397).
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0397.
- Touches: the lit shader's fog function, a core resource.

**Build.** New optional resource `FogHeight { base, falloff, sun_tint }` beside `Fog`: fog
thins with height and warms toward the sun. Applies to particles too (sprites and world
quads stay unfogged: labels and UI, decision 0397).

**Done when.** Reference image of a valley; `Fog` alone gives the old pixels.

## REN-11 Baked light for still scenes

- Status (REN-11): open
- Tier: Opus. Size: L. Wave: 3.
- Needs: REN-1.
- Decisions: 0398, 0399, 0400.
- Touches: `crates/engine-render/src/probes.rs`, a new bake operation.

**Build.** A grid of light probes (`LightProbes { extent, spacing }`) baked by an operation
(`light_bake`, deterministic, off the tick) so moving objects are lit by bounced light in a
static scene; more than four reflection probes, blended by distance. Light maps for static
meshes need a second UV set made by the engine: write that as an open question, not code.

**Done when.** A room lit only through a door shows colour bleed on a moving ball in
reference images; bake output is the same bytes twice; cost per frame recorded.

## REN-12 Materials on entities: tint, textures, world-space tiling

- Status (REN-12): done 2026-12-03, PR 183, level usable
- Proof (REN-12): tests `surfaces` (tint keeps texture, textured cube, tiling, occlusion,
  normal map, square world tiling) and `game_shader::bulk_copies_read_their_own_value`;
  reference `surfaces.png` (432d03ed4c38); every other reference byte-identical to main; stability
  `render-3d-surfaces`; drift hash unchanged. Cost at 1920x1080, software GPU (cloud, 4
  cores): scene p50 54 to 57.5 ms, +3.3 ms with textures on, record +0.02 ms.
- Unchecked (REN-12): `surfaces.png` is over tolerance on a desktop GPU (1.6% of pixels, checker edges; OWN-1); headset cost; skinned parts keep their
  own textures; ray-traced reflections show the model's own textures.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: WLD-6 blockouts with textures, kits that tint models.
- Decisions: 0401, 0402.
- Touches: `crates/engine-core/src/spatial.rs`, extraction, the lit shader.

**Why.** `Material` replaces a whole model's look with three numbers and has no texture
(gap G21). A generated model loses its textures when a script tints it, and a built-in
shape cannot be textured at all.

**Build.** New optional components; `Material` is unchanged.
1. `Tint { color }`: multiplies the base colour and keeps the model's own textures.
2. `MaterialTextures { base_color, normal, metallic_roughness, emissive, occlusion, tiling,
   offset }` for built-in shapes and as an override on models.
3. `WorldTiling { metres }`: textures repeat by world size and by surface direction, so a
   stretched blockout box is not smeared.
4. A per-copy value on bulk draws that game shaders can read.

**Done when.** Pixel tests for tint over a textured model and a textured cube; a scaled wall
keeps square bricks in a reference image.

## REN-13 Particle depth

- Status (REN-13): done 2026-12-03, PR 182, level usable, effect prefabs pending, OWN-1 pending
- Proof (REN-13): `tests/particles.rs` (10 GPU tests, soft: MSAA 4 and 1, bloom, render scale); refs `particles-weather.png`, `particles-effects.png`, `particles-soft.png`; `particles.png` byte-identical. Lavapipe (cloud, 4 cores), 1080p MSAA 4: 100,000 particles none 11 ms, plain 47, all parts 72, 4-segment trails 109; soft (PR 375) p50 +4.4 ms, +4.5 at 1x.
- Unchecked (REN-13): effect prefabs wait for the kits (AI-5); hardware cost (OWN-1); per-particle lighting; stereo not pixel-tested; soft fades only against opaque models.
- Tier: Opus. Size: M. Wave: 2.
- Needs: REN-9 for soft particles.
- Decisions: 0403, 0404, 0406, 0407.
- Touches: `crates/engine-render/src/particles.rs`, `particles.wgsl`, core component.

**Today.** `ParticleEmitter` draws camera-facing particles computed from game time alone
(decision 0282): one shape, a start and end colour and size, no bursts.

**Build.** Keep them stateless. Add, as new optional components: bursts at a tick; emitter
shapes (cone, sphere, box, ring); colour and size curves; sprite-sheet frames; drag and
drift noise; stretched and trail particles; lit particles. A set of ready effects (fire,
smoke, sparks, dust, rain, snow, hit, heal) as prefabs in the kits. Also (from a game's
needs): a random size per particle, gravity along the emitter's own axis, thinning an
emitter without moving live particles (`ParticleDensity`), and emitters and lights that view
code draws without making them world state (`ParticleDrawHooks`, `LightDrawHooks`).

**Done when.** One reference image per feature at a fixed tick; the same tick always gives
the same image; 100,000 particles cost is recorded.

## REN-14 Clouds, rain and snow

- Status (REN-14): done 2026-12-11, PR 383, level usable
- Proof (REN-14): `tests/clouds.rs` (clouds-clear/broken/overcast/rain/snow/rain-shelter
  references; clear equals no `Clouds`; no drop between the eye and a roof; a weather field
  sets cover by place and snow at the camera; stereo one pass equals two, bloom, `RenderScale`);
  every other reference unchanged; stability `render-3d-clouds`. Lavapipe 1080p, MSAA 1, p50
  over 66 ms: broken cloud +21 ms, rain 25 mm/h +12, snow 4 mm/h +16 (about 10 and 7 ms/Mpx).
- Unchecked (REN-14): OWN-1 of 2026-12-11: main pass 0.92 ms in the headset (under 1 ms), p99 4 to 4.5x p50 (look at it); snow not timed; no half-resolution
  pass; the standard material does not read `weather_wetness()`.
- Tier: Opus. Size: M. Wave: 2.
- Needs: REN-8; WLD-14 for weather that varies by place (without it one global setting).
- Decisions: 0408, 0409.
- Touches: `crates/engine-render/src/renderer/sky_dome.rs` (a second entry point),
  `pbr.wgsl` (the cloud shade), new renderer files `clouds.rs` and `precipitation.rs`.

**Build.** New optional resource `Clouds { cover, height, thickness, speed }`: a cloud
layer in the sky pass, lit by the sun and moon, casting a moving shade on the ground, its
cover and drift read from `Weather` where there is one. New optional resource
`Precipitation { kind, rate }`: rain or snow drawn round each view as depth-tested
streaks, denser with rate, slanted by `Wind`, stopped by roofs through a small depth
image from above; a wetness value materials may read. Presentation only.

**Cost.** Stated per megapixel; a target of 1 ms of GPU time per eye at headset size for
both together, with a half-resolution cloud pass as the quality setting.

**Done when.** Reference images: clear, broken cloud, overcast, rain, snow, and under a
roof; a scene without the resources is pixel-equal to today; cost recorded on the
software renderer and listed for a hardware run.

## REN-15 Game shaders: the gaps a real game meets

- Status (REN-15): done 2026-12-11, PR 399, level usable, OWN-1 pending
- Proof (REN-15): `cargo test -p engine-render --test game_shader_gaps` (cut shadow, 32-bit height slope checked texel by texel, layers of halves, sorted panes from both sides and at half scale, stripes with and without levels, three curves, single-pass stereo equal to two passes); 9 reference images `game-shader-*`, `tone-*`; lavapipe 1080p: 1,024 cut casters +13 ms, levels of 1 MP +7.5 ms per write.
- Unchecked (REN-15): hardware costs (OWN-1); skinned parts' cut shadows; crossing objects sort by origin only.
- Tier: Opus. Size: M. Wave: 2.
- Needs: none. After REN-9 in the same chain (both change the blended phase).
- Decisions: 0596, 0597.
- Touches: `crates/engine-render/src/renderer/game_shader.rs`,
  `crates/engine-render/src/renderer/game_image.rs`,
  `crates/engine-render/src/renderer/shadows.rs`, `crates/engine-core/src/image.rs`,
  SHADERS.md.

**Why.** SHADERS.md, "Limits", lists what a game shader cannot do. A game that draws most of
its world with its own shaders meets five gaps at once. Leaves cut out with `discard` cast
solid shadows. A shader reads 8-bit colour only, never numbers. Blended game-shaded draws
are not sorted between objects. An image made in code has no smaller levels, so it shimmers
far away. And the tone curve is one filmic fit, which shifts the colours a stylised game
chose.

**Build.**
1. Shadows from cut-out pixels: a material may ask the shadow pass to run its shader's cut,
   so the shadow has the shape of what is drawn. Opaque materials keep today's pass.
2. Data images: a `GameImage` may hold 8-bit colour (today), or 16-bit or 32-bit floats with
   one, two or four channels, read as numbers and never as colour; and it may be an array of
   layers of one size. Limits per format are stated and checked when the image is stored.
3. Blended game-shaded draws are sorted back to front between objects by view depth, with
   the entity id as the tie, together with the standard blended draws.
4. Smaller levels for a game image on request, made on the GPU when it is stored.
5. `ToneMapping` gains a choice of curve: filmic (today's, the default), neutral (no hue
   shift) and none after exposure.

**Cost.** Each part is opt-in: a scene that uses none draws the same pixels at the same
cost. State the cost of a cut-out shadow pass per thousand casters and of smaller levels per
megapixel stored.

**Done when.** Reference images: a cut-out tree with a leaf-shaped shadow; a slope coloured
from a 32-bit height image, checked against values worked out in the test; two crossing
blended game-shaded objects in the right order from both sides; a striped game image at a
grazing angle with and without smaller levels; one scene under each curve. Every existing
reference image is unchanged; mono, stereo and `RenderScale` are covered; SHADERS.md
"Limits" loses the lines this closes.

**Not in this package.** Textures of their own for post shaders. Shadows of skinned parts
from a game shader's `vertex` function.

## REN-16 Clouds and weather seen from above

- Status (REN-16): done 2026-12-12, PR 415, level usable, OWN-1 pending
- Proof (REN-16): `tests/clouds_above.rs` (clouds-above-front/ground/climb-below/inside/above/
  round references; no jump at base or top; no `Clouds` changes nothing; half resolution,
  stereo one pass equals two, `RenderScale`); REN-14 references unchanged; stability
  `render-3d-clouds-above`. Lavapipe 1080p, MSAA 1, p50: front from 50 km +161 ms (78 ms/Mpx),
  half resolution +70 (34 ms/Mpx).
- Unchecked (REN-16): hardware cost (OWN-1); long stability run; fronts across
  round-world face edges, not tried with PHY-15; air glow round a planet (open question).
- Tier: Opus. Size: M. Wave: 2.
- Needs: REN-14, WLD-14; WLD-12 for the view scale. WLD-15 for a round world (without it
  that image is left pending).
- Decisions: 0598.
- Touches: the cloud pass of REN-14 (a file of its own),
  `crates/engine-render/src/extract.rs`.

**Today.** REN-14 draws cloud as a layer over the viewer's head and rain round the camera. A
view from far above (a map view, an eye at `ViewScale` 1,000, a world held in a hand) is
over the layer and sees none of it: the weather field has fronts and storms, and from above
the land is clear.

**Build.**
1. The cloud layer drawn from outside: a shell at cloud height over flat terrain or over a
   round world, shaded from the weather field's cover (the rectangle read REN-14 uses), with
   thickness, the sun's light on its top and the shadow it casts on the ground, so a front
   is seen crossing a land.
2. One look from below, inside and above: a camera that climbs through the layer sees fog,
   then the top, with no jump at a set height.
3. Rain and snow seen from afar: shafts under cloud where the field says it falls, drawn in
   the cloud pass, not as particles.
4. Detail by distance: the field's coarse cells from far off, noise added only near. The
   cost follows the pixels covered, never the size of the world.

**Cost.** Stated per megapixel, as REN-14 does: a target of 1 ms of GPU time per eye at
headset size with cloud filling the view, and a half-resolution pass as the quality setting.

**Done when.** Reference images: a front over a coast from 50 km up; the same front from the
ground (REN-14's image unchanged); a climb through the layer at three heights; a round world
with weather, seen whole, once WLD-15 is on main. A scene without `Clouds` is pixel-equal to
today; cost recorded on the software renderer and listed for a hardware run
(`OWN-1 pending`).

**Not in this package.** Lightning and other effects a game draws itself. The glow of air
round a world seen from outside it: say what `Sky` lacks for that in an open question.

**Open question (REN-16).** The glow of air round a world seen from outside needs what `Sky`
does not hold: the atmosphere's thickness over the ground and a centre and radius to draw it
round (`Sky` is a backdrop at infinity over flat ground). Choices: `Sky` reads `RoundWorld`
and gains a thickness, or a resource of its own holds both (decision 0598).

**Later, not planned now.** Temporal anti-aliasing and motion blur (need motion vectors),
light shafts through fog, virtual geometry, dynamic global illumination, vendor upscalers.
