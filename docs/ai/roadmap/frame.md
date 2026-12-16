# Roadmap: delivering frames and what they cost (FRM)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. How the picture looks is in [rendering.md](rendering.md). Decision
numbers for this area: 0410 to 0424 (spare: none; 0422 taken by FRM-2; lent to WLD-14, decision 0333).

## Area rules

- Budgets and how to measure are in PERFORMANCE.md and RENDER-COST.md. A change on the frame
  path runs the performance proofs and says where a number was measured. Numbers from the
  software renderer in CI show a direction, not a hardware result; hardware runs are owner
  sessions ([owner.md](owner.md)).
- Nothing here may change what a tick computes. Frame pacing, interpolation, culling and
  caches are presentation: `state_hash` is the same with a feature on and off, and a test
  says so.
- A headless screenshot (`observe_screenshot`) draws the exact tick, with no interpolation
  and no history, so reference images stay reproducible.
- Caches are bounded and rebuilt after a device loss or a crash (MEMORY-AND-CRASHES.md).
- The window loop (`crates/engine-render/src/window.rs`) is shared with the editor
  workstream (decisions 0130 to 0139), CORE-1 and INP-1. Keep edits small and check open
  pull requests first.

## FRM-1 Smooth motion between ticks

- Status (FRM-1): done 2026-12-03, PR 173, level usable, OWN-4 pending, OWN-3 pending
- Proof (FRM-1): `cargo test -p engine-render --test frame_interpolation` (144 fps over 60 ticks even within 1%, slow motion, teleport, spawn, `MotionSnap`, off-then-on, cameras with `LookAt`, poses, equal `state_hash`, `extract` unchanged); `engine_budgets::frame_interpolation_budgets` release: record 0.65 ms, blend +1.0 ms for 10,000 models; drift hash unchanged; Linux cloud container, no GPU.
- Unchecked (FRM-1): never watched in a real window at high refresh (OWN-4) or a headset (OWN-3); editor play mode and draw hooks still draw the latest tick (0411).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: smooth slow motion (CORE-1), high-refresh screens.
- Decisions: 0410, 0411.
- Touches: `crates/engine-render/src/extract.rs` (`extract_at`),
  `crates/engine-render/src/window.rs` (`frame`), `crates/engine-cli/src/xr.rs`.
  Collides with: CORE-1, INP-1 (window loop).

**Why.** The simulation ticks at a fixed rate; screens refresh at 60, 90, 120, 144 hertz or
more. Today each frame shows the latest tick, so motion stutters whenever the two rates
differ, and slow motion would show one step at a time.

**Today.** `frame` calls `extract(&self.sim.world)`. `extract_at(world, alpha)` exists but
only passes `alpha` to bulk-draw hooks and to shader time. The leftover time in the
accumulator is not used for drawing.

**Build.**
1. A cache outside the simulation with each entity's previous-tick world placement, keyed
   by scene id, updated after every tick.
2. With the new optional resource `FrameInterpolation { on, snap_distance }`, the window and
   headset loops draw at `alpha = accumulator / dt`, blending previous and current
   placement (position and scale straight, rotation along the short arc). Cameras blend
   too; `LookAt` is applied after blending.
3. No blend for an entity that is new this tick, was `Inactive`, or moved more than
   `snap_distance` in one tick (a teleport). Scripts can force a snap for one tick.
4. Skinned poses and particles are sampled at the blended time (they are functions of
   time). Bulk-draw hooks already receive `alpha`.
5. This adds up to one tick of display delay; say so in the component text.

**Done when.**
- A window-loop test with a supplied clock (144 frames per second over 60 ticks per second):
  a body at constant speed is drawn at evenly spaced positions within 1%, where today's
  code gives repeated positions.
- A teleport and a spawn do not smear; a test pins both.
- `state_hash` is equal with the resource present or absent apart from the resource itself;
  headless screenshots are byte-equal to today's.
- Cost for 10,000 moving entities recorded and budgeted.

## FRM-2 No hitches: warm-up and caches

- Status (FRM-2): done 2026-12-03, PR 184, level usable
- Proof (FRM-2): `cargo test -p engine-render --test warm_up` (showcase: zero pipelines after frame 1 over 240 ticks, equal `state_hash`; fade to see-through, late emitter counted then avoided by `warm_up`, one upload per frame at budget 0, all pipelines through the maker); 17 stability render modes 0 late over 150 ticks; second start with the driver's shader cache 6.3 s to 1.9 s (5 scenes); disk cache dropped (0422): wgpu's cache kept 96 bytes, first frame 2.0 s with it, 0.86 s with the driver's cache; Linux cloud container, lavapipe.
- Unchecked (FRM-2): phone Vulkan drivers without their own cache (0422); emitters, game shaders or bloom first used in play, prefab-only models and sprite images are not foreseen (counted).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0412, 0422.
- Touches: pipeline creation (`crates/engine-render/src/renderer/variants.rs`,
  `renderer.rs`), `crates/engine-render/src/frame_stats.rs`.

**Why.** The first time a material, light type or effect appears, its pipeline is built in
the middle of play and a frame is late. Players see it as a stutter at the worst moments.

**Build.** Find every pipeline variant a scene can need from its data and build them before
the first frame and when a scene is added; a disk cache of compiled pipelines where the
backend supports one, in the user cache folder, bounded and safe to delete; texture and
mesh uploads spread over frames under a time cap (model streaming of decision 0068 is the
pattern); a counter of pipelines created after warm-up in `observe_stats`.

**Done when.** A run of the showcase scene creates zero pipelines after its first frame
(test on the software renderer); the stability report shows the worst frame after warm-up;
a second start is faster where a cache exists, with numbers recorded.

## FRM-3 Cameras: viewports, layers and drawing to an image

- Status (FRM-3): done 2026-12-06, PR 208, level usable, OWN-4 pending
- Proof (FRM-3): references `cameras-split.png` (fb5af3c3, scene hash 6f4c148b) and `cameras-monitor.png` (92bfc94b, 2727465a), 60 ticks; tests `camera_views` (views, HUD, image on a model from frame 1, weapon over a door post, one camera unchanged), `camera_stats`, `leaks`; stability modes `render-3d-cameras-*`; every other reference image pixel-identical to main; `perf_suite` render cases vs main: same images and allocations, CPU within noise; drift hash unchanged. Cloud Linux, lavapipe.
- Unchecked (FRM-3): a real window and split-screen input (OWN-4); Windows images (CI); editor and headset loops still draw one camera.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: local split-screen (with INP-4), mirrors, monitors, minimaps.
- Decisions: 0413, 0414.
- Touches: core (new components), extraction, the view loop in the renderer, the window's
  camera choice (`pick_camera`).

**Today.** `Camera` has a projection and a clear colour. The window draws one camera. Camera
shots during play can save another camera to a file (decision 0286).

**Build.** New optional components: `CameraView { rect, order }` draws a camera into part
of the window (several cameras tile or overlap); `CameraTarget { image, width, height }` draws
it into an image usable as a texture or UI image (`camera:<name>`; `game:` names CPU images,
decision 0413); `RenderLayers { mask }`
on cameras and entities chooses what each camera sees. Screen UI can be tied to one view
(`UiView { camera }`). Each view states its cost in `observe_stats`.

**Done when.** Reference images: two-player split screen, a minimap from a top camera, a
monitor showing another room; a first-person weapon drawn on its own layer does not clip
into walls; the single-camera path costs what it costs today.

## FRM-4 Lines and trails

- Status (FRM-4): done 2026-12-10, PR 316, level usable
- Proof (FRM-4): `cargo test -p engine-cli --test line` (lines scene hash and reference image `examples/reference/lines.png`, repeats; trail holds 73 points at 1.2 s, bounded, identical after save and restore; hook output; `line.line` refusals), `cargo test -p engine-core --lib ribbon`; release `engine_budgets::line_budgets`: 1,000 lines and 1,000 trails draw in 1.04 ms, 1,000 trails record in 0.04 ms (cloud Linux, 4 cores, software renderer); drift hash unchanged.
- Unchecked (FRM-4): no GPU cost or look on real hardware; ribbons use the latest tick (no FRM-1 blend); no taper, texture or round caps; parents' transforms are not applied. Decision 0415.
- Tier: Sonnet. Size: M. Wave: 2. Escalate if a new render pass is needed.
- Needs: none.
- Decisions: 0415.
- Touches: a new small crate or module using `QuadDrawHooks`, core components.

**Why.** Lasers, ropes, aim guides and motion trails are common; the porting table lists
`LineRenderer` and `TrailRenderer` as gaps. A rope joint has nothing to draw it.

**Build.** Component `Line { points, width, color, end_color, closed }` drawn as
camera-facing ribbons; `LineBetween { a, b }` follows two entities; `Trail { seconds, width,
color, end_color }` keeps recent positions in a bounded component written by a system
(simulation state, so a screenshot at a tick is reproducible).

**Done when.** Reference images for each; a trail's points are the same after save and
restore; 1,000 lines meet a stated budget.

## FRM-5 Less CPU time per frame

- Status (FRM-5): done 2026-12-11, PR 353, level slice, gain pending
- Proof (FRM-5): `proofs/performance.md` (FRM-5); reference images and drift hash unchanged; `draw_bundles_leave_the_image_unchanged` in `engine-render/tests/render.rs`
- Unchecked (FRM-5): OWN-1 of 2026-12-11 (proofs/hardware-gpu.md): desktop CPU frame 0 to 0.4% lower than before FRM-5 (5.26 to 5.25 ms), not 30%; recording unchanged at 3.9 ms; bundles no gain (+0.07 ms). Kept as is, flagged for the performance pass; choices (b) to (d) open again.
- Tier: Opus. Size: L. Wave: 2.
- Needs: FRM-2 merged (same code paths).
- Decisions: 0416, 0417.
- Touches: the prepare and draw-recording code in the renderer, `crates/engine-render/src/cull.rs`.

**Why.** After the optimisation pass (decisions 0300 to 0304) the frame on a desktop GPU is
limited by CPU-side recording of draws, not by the GPU (proofs in `docs/ai/proofs/performance.md`).

**Build.** Measure first. Then, in order of gain: instance data that stays on the GPU for
entities that did not move, updated by chunk; draws issued from GPU-side lists where the
backend allows; recorded command lists reused for shadow passes whose contents did not
change; far shadow cascades updated every few frames; recording spread over threads.
Each step keeps images identical.

**Done when.** The realistic benchmark scene's CPU frame time falls by at least 30% on the
same machine, with before and after in the proofs file; all reference images pass; the
change is listed for a hardware run.

**Settled (FRM-5), 2026-12-11: (a), the owner took the slice.** On the 4-core cloud VM with lavapipe the CPU frame fell 18%, not
30%: the driver allocates per recorded command, a share nothing above touches. Done: instance
upload filled on the pool beside recording, grouping memo, one cascade sweep, fewer per-tick
allocations; bundles opt-in (no gain here); two-thread finish dropped (no gain). Choices:
(a) take the slice and judge 30% on the OWN-1 desktop run; (b) GPU-resident instances (88%
of the scene's instances move, small gain); (c) one shared vertex and index buffer so draws
bind less (fewer commands); (d) far cascades every few frames (changes images while moving).

## FRM-6 Not drawing what is hidden

- Status (FRM-6): done 2026-12-11, PR 378, level usable, gain pending
- Proof (FRM-6): `cargo test -p engine-render --test occlusion` (3 x 3 room building, 26 recorded camera frames, each pixel-equal on and off, at most 30.8% of 185 instances drawn, shadow-map draws unchanged, equal `state_hash`); `occlusion` and `cull` unit tests; ignored `measure_occlusion_cost_and_saving` in release: culling 0.09 ms a frame, frame 12.3 to 9.8 ms at 320x180, 57.2 to 52.5 ms at 720p; reference images and drift hash unchanged. Linux cloud machine, software GPU.
- Unchecked (FRM-6): OWN-1 of 2026-12-11 (proofs/hardware-gpu.md): `occlusion` 3 of 3 pass on the desktop GPU, but no frame gain (320x180 0.49 ms off, 0.56 on; 1280x720 2.65 vs 2.68; culling 0.10 ms): kept, judge on a heavier scene in the performance pass; dense imported models rarely occlude (over 512 triangles); shadow maps not occlusion culled (0419).
- Tier: Opus. Size: L. Wave: 2.
- Needs: none.
- Decisions: 0418, 0419.
- Touches: `crates/engine-render/src/cull.rs`, a new file.

**Today.** Frustum culling and level of detail only (decision 0080). Everything inside the
view is drawn, even behind walls.

**Build.** Resource `OcclusionCulling`: large occluders drawn into a small depth image on
the CPU, bounding boxes tested against it, conservative so nothing visible disappears.
Works per view and for shadow passes where it is safe.

**Done when.** A building interior draws under a third of its instances along a recorded
camera path, with every frame pixel-equal to culling off; time spent culling is less than
time saved, with numbers.

## FRM-7 Seeing what the renderer does

- Status (FRM-7): done 2026-12-06, PR 215, level usable
- Proof (FRM-7): references `debug-<view>.png` of the showcase for all nine views; tests `debug_views` (references, counts equal to the lit frame, lit again after, level of detail colours), `observe_frame` (hand-counted scene: 1 draw, 4 drawn, 2 culled, 48 triangles; paging; every view via the agent); every other reference image unchanged; drift hash unchanged. Cloud Linux, lavapipe.
- Unchecked (FRM-7): `perf_suite` not run (one uniform branch per fragment; main's budget jobs measure); debug views on a desktop GPU by tests only (OWN-1); Windows images (CI); overdraw and wireframe leave out skinned models.
- Tier: Sonnet. Size: M. Wave: 1. Escalate shader changes that touch more than debug output.
- Needs: none. Unlocks: TLS-2, AI-10.
- Decisions: 0420.
- Touches: `crates/engine-agent/src/observe.rs`, a debug variant of the lit shader.

**Why.** An agent cannot look at a picture and say why it is dark or slow. It can read
numbers and compare labelled images.

**Build.** `observe_screenshot` gains `view`: base colour, normals, depth, roughness and
metallic, light count, shadow cascade, level of detail, overdraw, wireframe.
`observe_frame`: draw calls, triangles, instances drawn and culled, textures and their
memory, time per pass (from `crates/engine-render/src/pass_timer.rs`), paged and under
2 KB by default.

**Done when.** Each view has a reference image of the showcase scene; `observe_frame`
numbers match a hand-counted scene; skills `sproutyard-find-slowdown` and
`sproutyard-tune-render-cost` name them.

## FRM-8 Frame pacing and automatic resolution

- Status (FRM-8): done 2026-12-11, PR 370, level slice, OWN-1 pending
- Proof (FRM-8): `cargo test -p engine-render --test frame_pacing` (supplied clock: scale within one step of the best under a load changing six times, free-running and 60 Hz vsync; cap at 30 to 240 fps within 0.5 ms with sleeps 0.9 ms late; scale stepped on one renderer; equal `state_hash`); `cargo test -p engine-settings pacing_settings_survive_a_restart`; drift hash unchanged. Cloud Linux, 4 cores, lavapipe.
- Unchecked (FRM-8): the window loop's calls never ran in a real window or on a GPU (OWN-1); release budgets not run here (headless paths unchanged); settings apply at window start (UI-6). Decision 0421.
- Tier: Opus. Size: M. Wave: 2.
- Needs: FRM-1, SHP-1.
- Decisions: 0421.
- Touches: the window loop, `crates/engine-render/src/scale.rs`.

**Build.** A frame-rate cap and a choice of sync modes as player settings; automatic
`RenderScale` between two bounds to hold a target frame time, changing in small steps; a
late-frame counter. All presentation, none of it in the state hash.

**Done when.** A supplied-clock test holds the target within one step under a changing
load; the cap spaces frames within 0.5 ms; settings survive a restart.

**Later, not planned now.** High dynamic range output, ray-traced skinned models, texture
streaming by detail level, compressed texture formats for phones (with PLT-3).
