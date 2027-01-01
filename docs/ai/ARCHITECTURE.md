# Architecture

## Crate map

| Crate | Responsibility | Depends on | Must NOT depend on |
| --- | --- | --- | --- |
| `crates/engine-core` | ECS world (`bevy_ecs`), type registry, JSON Schema, scene format and validator, fixed-step `Sim`, seeded RNG, errors as data, module trait and stages, data components (spatial, UI, actions, job arrays and `JobRunner`, decision 0070) | bevy_ecs, bevy_reflect, serde, serde_json, sha2, libm, host (game files, decision 0563) | any other sproutyard crate, wgpu, winit, rapier, kira, network |
| `crates/engine-l10n` | String tables (`marionette.strings`), the player's language's `Translations` for `{t:key}` at draw time, table checks, key extraction, pseudo language, machine drafts (decisions 0680, 0681) | core, host, serde, serde_json | render, winit, audio, any simulation system |
| `crates/engine-line` | Lines: `Line`, `LineBetween` and `Trail` (recent places kept as simulation state in `Stage::Effects`) drawn as camera-facing ribbons by a quad draw hook, built by `engine_core::ribbon` (decision 0415; feature `line`, default) | core | render, input, physics, audio, script |
| `crates/engine-path` | Paths: `Path` (straight, smooth through its points, or Bezier with handles) as cubic segments with an arc-length table, `PathSweep` outlines swept into game meshes (caps, banks, uv by length, mitred corners), `OnPath` movers, the `PathAccess` hook for scripts, `.glb` writing (decisions 0426, 0427; feature `path`, default) | core, libm | render, input, physics, audio, script |
| `crates/engine-host` | What the engine holds from the OS: `spawn` (children die with the engine), per-process run folder and stale sweep, `init`/`shutdown`, counting allocator (decision 0032), `files`: the one way loaders read a game's files (decision 0563) | libc (Unix), windows-sys (Windows) | any other crate |
| `crates/engine-assets` | CPU assets: glTF/GLB and STEP models, PNG, primitive shapes, built-in images and font | glam, gltf, png, host, step | wgpu, winit, any other sproutyard crate |
| `crates/engine-step` | STEP (CAD) reader: assemblies of B-rep solids to closed, named, coloured meshes with surface normals, same bytes on every system; safe Rust from stepmesh 0.2 (decision 0790, [CAD.md](CAD.md)) | libm, spade | every sproutyard crate |
| `crates/engine-render` | wgpu renderer (PBR, sprites, UI), offscreen capture, image diff, the window | core, host, assets, wgpu, winit, glam, bytemuck, pollster | physics, input, audio, agent |
| `crates/engine-input` | Action maps, input event queue, recording (actions, typed text, host answers), `Stage::Input` system | core, host | render, winit, physics, audio |
| `crates/engine-ask` | Language models while a game plays (decision 0665): `AskConfig` opt-in, the `*.ask.json` rules (answer fields, budget, fallbacks, notice), `ask` events answered by `AskHost` between ticks as recorded `answer` input, checked again as `ask_answer` events | core, host, input, providers | render, winit, audio, physics |
| `crates/engine-settings` | Player settings file, game keys, quality presets, settings requests and their host (decisions 0610, 0611) | core, host, input, l10n | render, winit, audio |
| `crates/engine-mods` | Mods: manifest, a game's rules, the player's enabled list in load order, checks (no native code, wasm imports, links, size), the content id peers compare, laying with confined reads (decisions 0619, 0620) | core, host | render, script, net |
| `crates/engine-gamepad` | Controllers (gilrs) to `pad:`/`axis:` device inputs, polled by window hooks (decision 0172) | gilrs | core, render, winit |
| `crates/engine-physics` | Rapier 3D/2D bodies from components, character controller, events, raycast, snapshots, `BodyAccess` probe and `BodyForces` taken in `gather` (decision 0483); round worlds (`GravityWell`, `PlanetCharacter`, decision 0230) | core, assets, rapier3d, rapier2d, postcard | render, input, audio |
| `crates/engine-scatter` | Scatter: `Scatter` places many copies (models or the built-in `mesh:scatter/grass` tuft) on the ground seam or scene colliders from a jittered grid and a seed, in cells rebuilt where the ground is edited; drawn through `BulkDrawHooks`, thinning with distance, grass swayed by `Wind` in the vertex stage; optional fixed cylinder colliders (decisions 0431, 0432; feature `scatter`, not default) | core, physics | render, input, terrain, audio |
| `crates/engine-hands` | Hands with any device (decisions 0517, 0518): `Hand` with a pointer, pad or tracked source, `HandTarget` with a kind from the core `HitKinds` hook, grab, carry by velocity, throw, two-hand holds, `HandFeedback`; owns `Grabbable` and `Held` and the carry code the headset module shares; gestures from recorded hand input (decision 0609: `HandGestures`, grip bands, templates, `hand_gesture` events); scripted hand steps and gestures | core, input, physics, libm | render, xr, script |
| `crates/engine-tilemap` | Tile maps: a grid level as one `TileMap` of text rows, drawn as sprite batches per 32 x 32 chunk, solid cells merged into fixed game bodies, edits that rebuild only their chunk (decisions 0440, 0441) | core, assets, physics, postcard | render, input, audio |
| `crates/engine-fluid` | Fluids: `FluidField` height-field columns (integer volumes in cm3, virtual pipes per density layer, chunks of 32 x 32 that sleep), dissolved types carried with their layer and `fluid_meet` events (decision 0480), bodies that float, drift and push fluid aside through core's `BodyAccess`/`BodyForces` seam, `FluidVolume` boxes, `FluidSwim` (decision 0483), fine tiles around `FluidFocus` entities over a coarse grid with exact seams (`FluidFine`, decision 0481), surface meshes per changed chunk and tile drawn by a bulk draw hook with a see-through game shader (`FluidSurface`, decision 0439), `FluidSource`, `FluidSink`, the `FluidLedger`, state strings written before the world is read as a scene; the `FluidAccess` hook for scripts (decisions 0719, 0477; feature `fluid`, not default) | core, jobs, assets, libm | render, input, physics, audio, agent, script |
| `crates/engine-cells` | World cells: a large world cut into square cells of added scene files, loaded and unloaded between ticks by the positions of `StreamAnchor`s (lead ticks, an entity budget per tick, arrivals switched off), member border crossings, changed cells kept in state, detail bands offered through core's `CellAccess` (decisions 0377, 0378) | core, sha2 | render, input, physics, audio |
| `crates/engine-weather` | Weather: `Weather` grid of six `i32` per cell (wind mm/s, cloud, rain nm/s, warmth, humidity) moved by the core slow system `weather` a strip of rows per tick from the last finished pass, seeded pressure centres, rectangle reads that keep rain totals at any cell size, paints, `WeatherWatch` events, the finished grid as text in `WeatherState`; the `WeatherAccess` hook (decisions 0423, 0424; feature `weather`, not default) | core, jobs, host | render, input, physics, audio, fluid |
| `crates/engine-audio` | Sound triggers, `hear` (3D gain, pan, rear low-pass, Doppler), headless sound log, layered `Music`, kira player with live voices (decision 0075) | core, host, kira | render, input, physics |
| `crates/engine-import` | Owned library, license declarations and records, Unity project and `.unitypackage` import, pool admission gate | core, assets, flate2, image | render, input, physics, audio |
| `crates/engine-nav` | Navigation on round, flat and 2D changing worlds: cube-sphere grids (`NavSurface`) and flat grids (`NavArea`, ground from the core shape queries physics offers), obstacles, shared route searches and crowd steering on `Jobs` (decisions 0231, 0232, 0485) | core, jobs, postcard | render, input, physics, audio |
| `crates/engine-jobs` | Deterministic data-parallel jobs (`Jobs` resource over rayon) | bevy_ecs, rayon | any other sproutyard crate |
| `crates/engine-providers` | AI provider interface (language, image, model3d), offline mock, Claude, Qwen and Tripo plug-ins as HTTP-as-data, `providers.json`, spend caps and ledger, keys files, network transport behind feature `net` | core, assets, sha2, schemars, ureq (optional) | render, input, physics, audio (decisions 0019, 0045) |
| `crates/engine-generate` | Asset generation: recipes, request-keyed cache, provenance, image approval, PNG and GLB post-processing (decision 0045) | core, assets, providers, glam, gltf | render, input, physics, audio, script |
| `crates/engine-anim` | Skeletal animation: `Animator` layers advanced and cross-faded on the tick, deterministic clip sampling and blending into a `Pose` (decision 0028); blend spaces and masked or additive overlays (decision 0074) | core, host, assets | render, input, physics, audio, script |
| `crates/engine-timeline` | Timelines: `*.timeline.json` files of clip, path, tween, active, camera, sound, event and caption tracks played by `Timeline`, every state a function of its time (saves, skips), names bound at load (decisions 0463, 0464; feature `timeline`, default) | core, host, anim | render, input, physics, audio, script |
| `crates/engine-xr` | XR gameplay on the tick: rig, tracked head and hands (poses are input actions), grab and throw, snap or smooth turn, stick movement, teleport, comfort vignette value (decision 0190) | core, input, physics, hands, libm | render, wgpu, openxr |
| `crates/engine-openxr` | Headsets through OpenXR: Vulkan device via wgpu-hal, a swapchain per eye rendered by `Renderer::render_views`, controller actions and hand tracking fed as input, haptics, vignette pass, `probe` (decision 0190) | core, render, input, xr, openxr, wgpu, ash | agent, physics |
| `crates/engine-ui3d` | Widget panels in the world and on the screen (default build, feature `ui3d`): `UiPanel` and `UiContent`, distance-field font atlas, layout, pointer and touch hook (`UiPointers`, recorded `ui.screen.*` actions), draws through `QuadDrawHooks` and `ScreenDrawHooks` (decisions 0200, 0201, 0524, 0525) | core, host, assets, fontdue | render, input, agent |
| `crates/engine-console` | The development console (feature `console`, development builds only): a drop-down `UiPanel` with a text field that exists while it is open, commands applied in `Stage::Input` from recorded text, `engine.command` for a game's own (decision 0638) | core, input, ui3d | agent |
| `crates/engine-script` | TypeScript game scripts: oxc type stripping, QuickJS-ng host, deterministic sandbox, `Stage::Script` system, hot reload, `sproutyard.d.ts` generator | core, host, anim (for `playClip`), rquickjs, oxc, libm | render, input, physics, audio, agent |
| `crates/engine-jobs-ts` | Job TypeScript: numbers-only TypeScript subset compiled to WebAssembly (oxc, wasm-encoder), run on `Jobs` in wasmtime instances, hot reload, `jobs.d.ts`, `JobsModule` (`JobSchedule` steps over `JobData`, the `JobRunner` for scripts, decision 0070) | core, host, jobs, oxc, wasm-encoder, wasmtime, libm | render, input, physics, audio, agent, script |
| `crates/engine-save` | Save games: `SaveFormat`, `.msave` files (header line plus checksummed body), slots with backups in a folder on disk or in memory (decision 0755), migrations, `SaveWriter` thread, `Autosaver` (decision 0076) | core, serde, sha2 | render, input, physics, audio, agent |
| `crates/engine-port` | Porting Unity C# and Unreal C++/Blueprint code: lexer and structural scanner, concept tables (`data/*.json`), port report, TypeScript skeletons, coordinate conversion | core, serde, schemars | render, input, physics, audio, import |
| `crates/engine-package` | Game packages per target: cargo or zigbuild build of the game binary, runtime file selection, manifest, licenses, reproducible zip (decision 0140) | core, host, sha2, flate2, schemars | render, input, physics, audio, script, agent |
| `crates/engine-editor` | Scene editor view (decision 0130): fly camera, CPU picking, inspector text, overlay as UI draws, edits planned as operation calls with undo, the window (`sproutyard edit`) and its offscreen twin (`editor_view`) | core, render, glam, winit | agent, input, physics, audio, script |
| `crates/engine-studio` | Sproutyard Studio (decision 0131): chat-first window on egui, game view from the engine renderer, change cards from scene diffs with undo through operations, coding agent bridge over MCP, offscreen `--shot` | core, host, render, editor, egui, wgpu, winit | agent, input, physics, audio, script |
| `crates/engine-net` | Co-op networking (decisions 0210, 0211): `Transport`/`Datagram` interfaces, reliability layer (`Endpoint`), loopback network with simulated latency and loss, UDP, host-stamped lockstep `Host`/`Client` with hash checks and late join, `NetModule` (`NetPlayers`), `Lobbies`, `simulate`; join codes through a relay with direct paths and Noise-encrypted sessions (`code_link`, feature `join-code`; decisions 0570, 0571), simulated home routers (`nat`) | core, input, bevy_ecs, serde, schemars; with `join-code`: chacha20poly1305, x25519-dalek, hkdf, sha2, getrandom | render, physics, audio, agent, any store SDK |
| `crates/engine-relay` | The relay program `sproutyard-relay` for join codes (decision 0570): rooms, forwarding, rate limits, bounded tables; `Relay` is plain data driven with virtual time in tests | net, sha2, getrandom, ctrlc, clap | agent, cli, render, any crypto (contents stay sealed end to end) |
| `crates/engine-platform` | Achievements and stats from a definitions file (`Tracker`), cloud files, three-way save-folder sync, `OfflinePlatform` (decision 0213) | serde, sha2, schemars | any sproutyard crate, any store SDK |
| `crates/engine-steam` | Optional Steam backend: `Transport`, `Lobbies`, `Achievements`, `CloudFiles` over the game's own steam_api library loaded at run time; no SDK files (decision 0212). Used by a game's binary only | net, platform, libloading | agent, cli (never in the `sproutyard` tool) |
| `crates/engine-agent` | The operation table (project, edit, session, observe, test), `Engine`/`EngineBuilder` (built-in modules plus a game's own), generated docs, MCP server | core, host, input, render, jobs, assets; physics, audio, anim, xr, script, import, pool, generate, port, jobs-ts, netplay, nav, save, editor, ui3d behind cargo features (decisions 0062, 0290), rmcp, tokio, schemars | clap |
| `crates/engine-cli` | The `sproutyard` binary and `main_with(engine)` for a game's binary: argument parsing and printing only | agent, render, core, clap | anything new: add logic to an operation instead |

Examples are games, not engine crates: `examples/rust-module` (template),
`examples/session-game` (sessions from a game's menus, decision 0817) and `examples/factory` (factory simulation, its benchmark scene and budgets, decision 0290).

Planned crates (not created yet): sproutyard-ai-runtime (line 10).
`engine-assets` will grow the asset pipeline (line 8).

## One tick

`Sim::step` (`crates/engine-core/src/sim.rs`) runs one `Schedule` on one thread
(`SingleThreadedExecutor`), stages in this order (`crates/engine-core/src/module.rs`).
Inside each stage the engine's systems run in named sets, chained in a fixed order
(`InputSet`, `LogicSet`, `EffectsSet`, ... in `crates/engine-core/src/sets.rs`, decision 0889),
so a game's systems never reorder them; a game system that names no place runs after the
stage's last engine set.

1. `Stage::Input`: `apply_input` (`crates/engine-input/src/lib.rs`) takes this tick's queued
   events, updates `DeviceState`, recomputes `ActionState` from the action map, records changes.
   Then the widget module's `ui_step` (`crates/engine-ui3d/src/module.rs`): pointers,
   clicks and focus, so a button's action is pressed before scripts run (decision 0535).
2. `Stage::Script`: `run_scripts` (`crates/engine-script/src/lib.rs`): for each entity
   with a `Script`, in id order, the module's hooks (`start` once, contact hooks for last
   tick's collisions, due timers, `update`). Decision 0022. Then entities whose `DestroyAt`
   tick has come get `onDestroy` and are removed (id order), and scripts first used by
   entities spawned this tick are loaded. Decision 0021.
3. `Stage::Logic`, in `LogicSet` order: the sky, structures and wind, headset and hands, panels,
   job schedules, then `nav_tick` (`crates/engine-nav/src/lib.rs`): obstacles, route searches, steering,
   moving `Direct` agents or writing `MoveIntent`; then `path_tick` (`crates/engine-path/src/lib.rs`):
   paths and sweeps that changed are built again, `OnPath` entities move; then `timeline_tick` (`crates/engine-timeline/src/lib.rs`):
   playing timelines step and their tracks write; then `tilemap_tick` (`crates/engine-tilemap/src/lib.rs`):
   chunks of tile maps whose cells changed get new batches and boxes.
   Then terrain. With the `fluid` feature, `body_tick` (`crates/engine-fluid/src/bodies.rs`)
   probes the dynamic bodies and writes `BodyForces`, `fluid_tick` (`crates/engine-fluid/src/lib.rs`)
   follows on the ticks its field steps: sources and sinks, then the grid's two passes over
   awake chunks; then `swim_tick` writes `FluidSwim`. Then `random_impulse`, `follow`,
   `integrate` (`crates/engine-core/src/builtin.rs`), tweens, race ghosts and sprite frames;
   slow-system slices; crowds; sprite animation.
4. `Stage::Physics`: `physics_tick` (`crates/engine-physics/src/lib.rs`): bodies for
   spawned entities and removal of bodies of removed ones (`sync`), kinematic targets,
   character controllers, Rapier step, collision events, write-back to components.
   Children: `hierarchy::place` runs before this stage and again after it; it writes the world
   `Transform` of every entity with `ChildOf` from its parent, parents first (decision 0272).
5. `Stage::Effects`: `play_sounds` then `advance_music` (`crates/engine-audio`): sound
   events, music layer levels (decision 0075); `animate` (`crates/engine-anim/src/lib.rs`):
   advance `Animator` layers, blend spaces and overlays, write `Pose` (decisions 0028, 0074).
   `nav_bake` (`crates/engine-nav/src/lib.rs`) probes new flat navigation areas and
   round surfaces here, because physics queries see colliders only after a step (decisions
   0485, 0489). `trail_record` (`crates/engine-line/src/lib.rs`) appends each `Trail` entity's place
   and drops points older than its `seconds` (decision 0415). They run in
   `EffectsSet` order: sounds, animation, the headset rig, trails, navigation probes, scatter,
   ghost recording.
6. `Stage::End`: `advance_clock` increments `SimClock.tick`.

After the stages, between ticks: a `SceneChange`, then `SceneRemove` and `SceneAdd` requests
(decisions 0176, 0349), then the world's `CellStreamer` if it has one
(`crates/engine-core/src/cells.rs`; the world cells module loads, switches on and unloads
cells there, decision 0377).

`dt` comes from the `FixedStep` resource (default 1/60). Nothing reads the wall clock.

## Schema, loader and saver from one source

- Types are registered in `Registry` (`crates/engine-core/src/registry.rs`) by short type
  name; each entry keeps `bevy_reflect` `TypeInfo` and type-erased `from_reflect`, `insert`,
  `get` functions.
- JSON Schema: `crates/engine-core/src/schema.rs` walks `TypeInfo`; doc comments become
  `description`.
- Loading: `crates/engine-core/src/scene.rs` parses JSON, validates each value through
  `TypedReflectDeserializer`, reports problems with exact positions (`json_span.rs`) and JSON
  pointers, then inserts.
- Saving: `extract` reads every registered type back through `TypedReflectSerializer`;
  `Scene::to_text` writes canonical JSON (sorted keys, entities by id, shortest floats, LF).
- Engine-wide registry: `engine_agent::engine::registry()` = built-ins + input, physics,
  audio, script types. Generated reference: `docs/ai/reference/components.md`.

## Operations: one table for CLI and MCP

- `crates/engine-agent/src/lib.rs`: `op(name, description, mutating, fn)` turns a typed
  function into a table entry with schemas from `schemars`. Modules: `project.rs`, `edit.rs`,
  `session.rs`, `observe.rs`, `scenario.rs`, `library.rs`, `script.rs`, `stability.rs`.
- CLI: `sproutyard op <name> '<json>'` and shortcuts in `crates/engine-cli/src/main.rs`.
- MCP: `crates/engine-agent/src/mcp.rs` (rmcp, stdio), one tool per operation.
- Read-only mode refuses mutating operations (`agent.read_only`). Generated reference:
  `docs/ai/reference/operations.md`.

## Live sessions and scene files

A session (`session_start`) is an in-memory copy of a scene with its own tick and RNG, alive as
long as the process holding it (the MCP server). Edits name exactly one target: `scene` (file:
validated, written atomically, canonical) or `session` (live world: the change is checked and
made in place, decision 0350; types a module can only follow by a rebuild reload the world,
keeping tick and RNG). File edits never touch sessions; session edits never touch files;
`session_save` writes a session to a file. Save games (`save_*`, decision 0076) write the same
state as snapshots into crash-safe `.msave` slot files. Snapshots (`session_snapshot`, `session_restore`) use
`Sim::save_state` / `Sim::restore`. See decision 0009.

## Renderer

`crates/engine-render/src/renderer.rs` (the pass list) and one file per pass under
`renderer/` (decision 0405), one render pass per view:

1. PBR models, instanced: one draw call per (asset, part, material override) group, per-instance
   model matrix and material factors in a vertex buffer, normal matrix computed in the shader.
   Bind groups: 0 view (dynamic offset, one slot per view), 1 lights, 2 material textures.
   Modules with many identical objects add a `BulkDrawHook` instead of entities (decision 0025);
   the hook gets a `BulkDrawContext` with the camera's eye and forward for culling and levels of detail (decision 0110).
2. Sprites, same view, alpha blended, depth-tested without depth writes.
3. UI in screen pixels (separate view buffer), no depth test.

Opt-in looks (decision 0063): with resource `Shadows`, a depth pass from the first directional
light runs before the views (view-buffer slot after the last view); `PointLight`, `SpotLight`,
`Emissive`, `SkyLight`, `ToneMapping` and `Fog` are uniforms and instance data read by the same
PBR shader behind flag bits. Absent data means the plain look, bit for bit.
Later looks: `Bloom` draws models into an HDR target, then a glow chain and a composite into
the final pass before sprites and UI (`post.rs`, decision 0064); `CastShadows` on a point or
spot light adds depth passes into one shadow map array (decision 0065); `Environment` adds a
CPU-prefiltered sky texture for diffuse and reflections and an optional sky background
(`environment.rs`, decision 0066); glTF emissive comes through a per-material uniform
(decision 0067). Remaining lighting (decisions 0090 to 0093): `ShadowCascades` puts 2 to 4 sun
maps in the sun's shadow map array; `Environment` reads `.hdr`/`.exr` (`engine-assets`
`hdr.rs`); `ReflectionProbe` pictures are captured in `prepare` and prefiltered like the
environment (`probes.rs`); `RayTracing` uses a variant of the PBR shader with ray queries
(`raytrace.rs`, `shaders/raytrace.wgsl`; stubs between `RT:BEGIN` and `RT:END` in `pbr.wgsl`),
its own pipelines and lights group, a BLAS per static part and a TLAS per frame, only on GPUs
with ray queries.

Meshes built in game code (`GameMeshes`, `mesh:<name>` assets, decision 0180) become
ordinary one-part GPU models in `renderer/game_mesh.rs`, re-uploaded (in place when sizes
match) when their version changes. Images made in game code (`GameImages`, `game:<name>`, decision 0184) get one GPU texture each
in `renderer/game_image.rs`, written in place when a new version keeps the size.
Game shaders (`ShaderMaterial`, decision 0181,
`renderer/game_shader.rs`) splice a game's WGSL `surface`/`vertex` functions into
`pbr.wgsl`'s hook block; their material data is bind group 3 and the shader slot is part of
the instanced group key.

`Renderer::render_views` takes several views (eyes) and prepares instances once for all of
them; `Offscreen::render_eyes` emulates a headset. `extract(&World)` (`extract.rs`) copies what to draw, so
rendering cannot change simulation state. Offscreen capture: `gpu.rs`; window: `window.rs`.

## Determinism

Forbidden in simulation code (systems and anything they call):
- wall-clock time (`Instant`, `SystemTime`);
- iterating `HashMap` / `HashSet` (use `BTreeMap` / `BTreeSet`, or sort);
- multithreaded execution or thread timing, except through `engine-jobs` following its
  rules (decision 0024);
- relying on ECS query order where order matters (sort by `SceneId`);
- `sin`, `cos`, `powf`, `exp`, `atan2` and other platform math in per-tick code (plain
  `+ - * /`, `sqrt` and `mul_add` are exact everywhere; use `libm`, as physics 2D does for
  `atan2`);
- unseeded randomness (only `SimRng`, seeded from `--seed` / `seed`);
- reading files during a tick (load in `Module::init`). Two exceptions, each read once when
  first needed: a script file first used by a spawned entity, and a mesh a spawned
  entity's `Collider` needs (decision 0021).

Scripts (TypeScript) have their own enforced sandbox: no clock, no `Math.random`, `libm`
math, `**` rewritten to `Math.pow` (decision 0022). Job TypeScript files (`*.job.ts`) are
deterministic by construction: WebAssembly arithmetic, canonical NaNs at stores, `libm` math,
chunks from the data, results in chunk order (decision 0030, `docs/ai/JOBS-TS.md`).

Rapier runs with `enhanced-determinism`. Test: same scene, seed, ticks and input give the same
hash (`crates/engine-core/tests/acceptance.rs`, `crates/engine-cli/tests/agent_e2e.rs`).

The list above is checked, not only reviewed (decision 0646): `sproutyard op
state_source_check` reads the folders in `determinism/source-check.json` (every crate with
a module, and the example game modules) for the wall clock, hash maps, platform float functions,
unseeded randomness and threads of their own. Each use that cannot change a result is in that
file's allow list with its reason; test `crates/engine-cli/tests/determinism.rs`. A game's
own Rust module can run the same operation with a configuration of its own.

What is promised (decision 0647), held nightly by `.github/workflows/determinism.yml` over the
hash set `determinism/hashset.json` (`sproutyard op state_hashset`), and weekly for an hour of
`examples/shared-world.scene.json`, which has every large system:

| Same hashes | Promised |
| --- | --- |
| Same build, run again | yes |
| Debug, release and distribution profiles of one engine version | yes |
| Any job thread count (`SPROUTYARD_JOB_THREADS`) | yes |
| x86-64 with or without fused multiply-add, ARM64 | yes |
| Linux and Windows | yes |
| Different engine versions | no: a change that alters a hash says so (RULES.md rule 10) |
| A windowed run against a headless one | only through a recording: live input differs |
| Different saved module state formats | no: restore needs the module's own version |

A red night names the run, the axis and the tick window; a dispatched run with `explain`
narrows it to one tick and the differing fields (the workflow's header says how).

## What feeds the state hash

`Sim::state_hash` = SHA-256 of the canonical scene text of the current world (every registered
component on entities with a `SceneId`, every registered resource present, including
`ActionState`, physics-written `Transform` / `Velocity` / `AngularVelocity` / `CharacterState`)
followed by `tick=<n>` and `rng=<state>`.

Not in the hash: `EventLog` (collisions, jumps, sounds), `SceneDir`, input `DeviceState`,
`InputQueue`, `InputRecording`, Rapier internals (`Physics` resource), session logs and stats.
Rapier internals and input state are carried by snapshots instead.

## Headsets (decision 0190)

`sproutyard xr <scene>` (`crates/engine-cli/src/xr.rs`) loads the scene and calls
`engine_openxr::run`: OpenXR instance, Vulkan made by the runtime and wrapped by wgpu
(`gpu.rs`), session, play space (stage, else local), one swapchain per eye. Per frame:
`xrWaitFrame`, controls read at the predicted display time and fed as input events
(`controls.rs`), ticks run to catch up, eyes located and rendered (`render_eyes`), vignette
(`vignette.rs`), `xrEndFrame` with one projection layer. In the tick, `engine-xr`
(`systems.rs`, `Stage::Logic`) moves the rig, places tracked entities, keeps hand history and
grabs or throws. Scripted poses (`engine_xr::pose::events`) drive the same systems with no
headset (`crates/engine-cli/tests/xr.rs`). Eye gaze (decision 0990) never becomes input: the
loop hands it to the game's one function (`EngineBuilder::eye_gaze`, `engine_xr::gaze`).
