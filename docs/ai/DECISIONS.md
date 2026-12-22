# Decisions index

Files are in `docs/decisions/`; each starts with the line `# NNNN: Title`.

Numbers (decision 0330):

- 0001 to 0329: listed below. A workstream that already has a block keeps using it and adds
  its rows here (the editor: 0130 to 0139).
- 0330 to 0339: the roadmap plan and its refreshes; rows below.
- 0340 to 0704: roadmap packages. Each package's numbers are on its "Decisions" line in
  its page under `docs/ai/roadmap/` (blocks per area: [ROADMAP.md](ROADMAP.md), "Areas").
  They get no row here, so parallel packages never edit this file. Their index is the
  title lines: `grep -h "^# 03[4-9]\|^# 0[4-7]" docs/decisions/*.md`.
- 0705 and up: other new work. Take the next free number and add a row below.

| # | Decision | Status |
| --- | --- | --- |
| 0001 | ECS is `bevy_ecs` standalone; schema from `bevy_reflect` | accepted |
| 0002 | Scene files are canonical JSON | accepted |
| 0003 | SplitMix64 RNG and SHA-256 state hash | accepted |
| 0004 | Render data components live in core; renderer is a separate crate | accepted |
| 0005 | Renderer architecture: wgpu forward PBR, batched sprites, per-view data | accepted |
| 0006 | Reference images and their tolerance | accepted |
| 0007 | Exact line and column for scene diagnostics | accepted |
| 0008 | MCP server on the official Rust SDK (`rmcp`) | accepted |
| 0009 | Live sessions and scene files are separate targets | accepted |
| 0010 | One operation table for CLI and MCP | accepted |
| 0011 | Engine modules and fixed stages | accepted |
| 0012 | Physics on Rapier with written-back state | accepted, proofs and cost done |
| 0013 | Input as actions, recorded at action level | accepted |
| 0014 | Audio decided in the simulation, played by the presentation layer | accepted |
| 0015 | Minimal UI as components, built-in bitmap font | accepted |
| 0016 | No identifying details in the repository | accepted, permanent |
| 0017 | The window hands input and frames to its caller through hooks | accepted |
| 0018 | Owned library, license declarations and the Unity importer | accepted |
| 0019 | Swappable AI providers, offline by default, spending gated twice | accepted |
| 0020 | Porting Unity and Unreal code: scan, concept tables, TypeScript skeletons, coordinate conversion | accepted |
| 0021 | Scripts spawn, clone and destroy entities (`onDestroy`) and set timers; all saved as state | accepted |
| 0022 | Game scripts are TypeScript on QuickJS-ng (spike: TypeScript against Luau) | accepted |
| 0023 | Performance budgets, checked by tests | accepted |
| 0024 | Deterministic data-parallel jobs | accepted |
| 0025 | Instanced, multi-view renderer and bulk draws | accepted |
| 0026 | Factory simulation module | accepted |
| 0027 | FBX to glTF conversion inside the importer | accepted |
| 0028 | Skeletal animation: clips on the fixed tick, GPU skinning and blend shapes | accepted |
| 0029 | The Unreal importer reads exports (FBX, glTF, images, T3D materials), diagnoses packages | accepted |
| 0030 | Job TypeScript: a numbers-only TypeScript subset compiled to WebAssembly for job bodies | accepted |
| 0031 | Stability suite per game mode: seeded soak runs, crash reports, every scene registered | accepted |
| 0032 | Memory and crash hygiene: no leaks, nothing outlives a crash (`engine-host`) | accepted |
| 0040 | Unity prefabs become flat Sproutyard prefabs in the owned library (`prefab_instantiate`) | accepted |
| 0041 | The CC0 pool: manifest with provenance and proof, admission rules, online libraries over `curl`, the asset lookup order | accepted |
| 0045 | Asset generation from recipes, cached by request, gated by a person | accepted |
| 0046 | Personal provider addresses and models (Qwen plan addresses) | accepted |
| 0047 | Owner may waive reference image approval in their personal config | accepted |
| 0048 | Slim generated models to their triangle and texture budgets | accepted |
| 0050 | Proof scenes are small original games built from operation recipes and tested by play | accepted |
| 0060 | Four standing focuses (modularity, token use, performance, graphics) in FOCUSES.md | accepted |
| 0061 | Small always-read docs with a size test; selectable and lean MCP tool listings | accepted |
| 0062 | Games add their own Rust modules and operations (`Engine::builder`, `engine_cli::main_with`); optional engine parts are cargo features | accepted |
| 0063 | Opt-in looks: shadows, point and spot lights, sky light, emissive, tone mapping, fog | accepted |
| 0064 | Bloom through an HDR target, opt-in (`Bloom`) | accepted |
| 0065 | Shadows from point and spot lights, per light (`CastShadows`) | accepted |
| 0066 | Environment lighting, reflections and sky background (`Environment`) | accepted |
| 0067 | glTF emissive materials (factor, texture, emissive strength) | accepted |
| 0068 | Models first needed mid-game decode on a background thread (`set_streaming`; window loop and render stability modes) | accepted |
| 0069 | Stability memory checks read the counted heap when the binary installs it (all platforms) | accepted |
| 0070 | Scenes and scripts run job TypeScript over job arrays saved with the scene (`JobData`, `JobSchedule`, `engine.jobs`, `JobDraw`) | accepted |
| 0071 | More CC0 sources: KayKit (GitHub mirrors, prefix-scoped) and cgbookcase; ShareTextures refused | accepted |
| 0072 | Unity Burst jobs port to the game's own Rust module; the scanner sees jobs, structs and partial classes; `port_scaffold` writes `jobs.rs` | accepted |
| 0073 | Saving copies state on the main thread and writes it elsewhere (`Sim::capture`); registered types need `Clone` | accepted |
| 0074 | Blend spaces (gradient band weights, phase sync) and masked or additive overlays as optional components | accepted |
| 0075 | 3D sound through one `hear` formula (distance curves, rear muffle, Doppler, head pose), live voices, layered `Music` | accepted |
| 0076 | Save games: `engine-save` with slots, crash-safe `.msave` files and backups, versioned saves with data and Rust migrations, background writer, autosave | accepted |
| 0077 | Crash-safe replace for any file: `engine_host::write_replacing` (temp beside target, flush, optional backup, rename); `SaveStore::write` uses it | accepted |
| 0180 | Meshes built in game code: `GameMeshes` resource, `mesh:<name>` assets, in-place updates, vertex colors for every mesh | accepted |
| 0181 | Game shaders: WGSL `surface`/`vertex` hooks spliced into the PBR shader (`ShaderMaterial`, `GameShaders`, `.wgsl` files), blend options, game time, `primitive:grid` | accepted |
| 0182 | Game shader option `// @no_fog`: fog distance times a composed constant, for sky domes and backdrops | accepted |
| 0183 | Colliders from game meshes: `TriMesh`/`ConvexHull` accept `mesh:<name>`, wait for the mesh, rebuild when it is stored again; `main_with_args` | accepted |
| 0184 | Images made in game code: `GameImages` resource, `game:<name>` images for sprites, UI, world quads and shader textures, rewritten in place each frame | accepted |
| 0185 | Skinned game meshes: `GameMesh` joints and weights, `BulkDraw::palettes` per copy, drawn by the GPU skinning pass, with a skinned variant of every game shader | accepted |
| 0080 | Frustum culling always on (pixel-identical, shadow casters kept); level of detail opt-in (`LevelOfDetail`, generated levels) | accepted |
| 0081 | Render scale 0.5 to 2 with a clamped Catmull-Rom upscaler and sharpening (`RenderScale`), opt-in | accepted |
| 0082 | Foveated rendering by skipping 2x2 quads outside an ellipse and filling them (`Foveation`), opt-in | accepted |
| 0083 | No DLSS (license forbids open source use; owner chose not to use it); vendor-neutral upscaling only | accepted |
| 0090 | Sun shadow cascades (`ShadowCascades`), sphere-fitted and texel-snapped | accepted |
| 0091 | HDR environment files: Radiance `.hdr` (own decoder), OpenEXR `.exr` (feature `exr`) | accepted |
| 0092 | Reflection probes (`ReflectionProbe`): captured on change, box-corrected | accepted |
| 0093 | Ray-traced shadows and reflections through ray queries (`RayTracing`), opt-in with fallback | accepted |
| 0100 | One shared performance suite with output checks (`perf_suite`, `perf_compare`), shared-machine lock and idle checks | accepted |
| 0101 | Shipping builds use fat LTO with one codegen unit (`--profile dist`); `release` stays | accepted |
| 0102 | Each sun shadow map draws only the casters inside it (`Culler::shadow_maps`, `RenderStats.shadow_instances`) | accepted |
| 0103 | Benchmark frames in flight (`--in-flight`, CPU and GPU overlap) and GPU time per pass (`--gpu-passes`, timestamp queries) | accepted |
| 0104 | Safe Rust outside C calls (`unsafe` only in listed FFI files, denied elsewhere by workspace lints); the owner's code rules in CODE-RULES.md | accepted |
| 0105 | No `unwrap`, `expect` or `panic!` outside tests (crate-root `deny`, hygiene test); impossible states become named errors or fallbacks | accepted |
| 0106 | Reference counts cloned with `Arc::clone` (crate-root `deny(clippy::clone_on_ref_ptr)`); redundant clones removed; every `Box<dyn>` kept as a real plug-in point | accepted |
| 0107 | Draw groups looked up by model address with a small multiply-rotate hash (`FastHasher`), sorted by full key after the loop | accepted |
| 0108 | Instance buffer built by moving indices and gathering each instance once into `write_buffer_with` upload memory | accepted |
| 0109 | Sun shadow maps leave out casters whose shadow lands outside the views' frustums seen along the light | accepted |
| 0110 | Bulk draw hooks get the frame's camera (`BulkDrawContext`: alpha, eye, forward) | accepted |
| 0140 | Game packages per target with one command (`sproutyard package`); Linux held to the glibc 2.31 Steam runtime floor; Steam Frame = Linux ARM64 | accepted |
| 0141 | First public release 0.1.0: prebuilt `sproutyard` for Windows x64 and Linux x64 (glibc 2.31, `dist`, with `net`), licenses and THIRD-PARTY.txt in each archive, draft GitHub release from a `v*` tag, human guides | accepted |
| 0142 | Every commit scanned for secrets in CI (pinned gitleaks, `.gitleaks.toml` with Anthropic, DashScope and Tripo key formats), part of the CI gate | accepted |
| 0130 | Scene editor view: crate `engine-editor` (feature `editor`), overlay as UI draws, CPU picking, edits as operation calls with undo, offscreen `editor_view` | accepted |
| 0131 | Sproutyard Studio: chat-first window (crate `engine-studio`, CLI feature `studio`) on egui and the engine renderer; AI is a coding agent program over MCP (Claude Code default, `SPROUTYARD_STUDIO_AI`); change cards from scene diffs, undo through operations; `--shot` offscreen twin | accepted |
| 0150 | Game starter: a brief (or a prompt) and genre templates with an autopilot make a playable, tested game (`game_brief`, `game_make`, `sproutyard make`) | accepted |
| 0151 | Game interview before making from a prompt: fixed questions with guesses (`game_interview`), answers folded into the brief and kept in `interview.json`; a bare prompt is refused unless the person declined | accepted |
| 0152 | Starter counts (`pickup_count`, `enemy_count`), README and STATE.md state the real game, refresh refuses to erase a hand-edited CONFIG block (`overwrite_config`) | accepted |
| 0160 | Task skills in `.claude/skills` that agents load by themselves; compiled in, installed into games (`skills_install`), readable through operations, checked by a test | accepted |
| 0161 | Handoff files in every game project (`docs/ai`, `docs/decisions`), one file per claim and session; `handoff_status`, `handoff_claim` (refuses overlaps, reserves decision blocks), `handoff_note` | accepted |
| 0162 | Proofs in one file per area under `docs/ai/proofs/`; `PROOFS.md` is the index | accepted |
| 0170 | Windowed play picks present mode, frame queue, frame cap; borderless fullscreen toggle; cursor lock | accepted |
| 0171 | Focus loss releases held input; hidden windows sleep; vsync frame times snap to the refresh | accepted |
| 0172 | Gamepads through gilrs in `engine-gamepad`, polled by window hooks | accepted |
| 0173 | Every windowed run measures frame pacing and input latency (`FrameStats`, `--frame-stats`) | accepted |
| 0174 | Games control the cursor lock and closing the window (`WindowControl`); focus changes are the input `window:Focus` | accepted |
| 0175 | Screen UI clips to a rectangle (`UiClip`, cut on the CPU, clicks too); the mouse wheel is the input `axis:MouseWheel` | accepted |
| 0176 | Games change the running scene: `SceneChange { path }`, honoured by `Sim::step` after the tick (headless and windowed alike), tick, RNG and event log kept | accepted |
| 0190 | Headsets through OpenXR: poses enter as recorded input, gameplay in `engine-xr`, the runtime in `engine-openxr` (Vulkan through wgpu-hal, one swapchain per eye) | accepted |
| 0191 | An XR rig rides a character body (`XrCharacter`): stick and room-scale steps become a `MoveIntent`, turns about the body's up, the rig follows the body after physics (`XrSystems` to order game systems); flat controllers read `MoveIntent` | accepted |
| 0200 | World-space UI: one entity per panel, distance-field quads through a generic `QuadDrawHooks`, optional crate `engine-ui3d` (feature `ui3d`), no shipped font | accepted |
| 0201 | UI input is a `UiPointers` hook (rays and touch) any source fills; events and item values change in `Stage::Logic` | accepted |
| 0202 | Screen UI on a world canvas: `UiOnCanvas` (core) moves `UiNode`s onto a `UiCanvas` (ui3d) drawn as world quads and pressed by `UiPointers`; the screen and mouse skip them | accepted |
| 0210 | Co-op networking is host-stamped lockstep over a pluggable transport (`engine-net`): reliability layer, loopback with simulated loss, UDP, hash checks, late join by snapshot | accepted |
| 0211 | Networked input is per-player actions `p<slot>.<action>` and a `NetPlayers` resource | accepted |
| 0212 | Steam is an optional backend that loads the game's own steam_api library at run time (no SDK files) | accepted |
| 0213 | Achievements, stats and cloud files behind interfaces, offline backend, three-way save-folder sync (`engine-platform`) | accepted |
| 0214 | Hosted sessions (host owns the world, guests connect), LAN discovery, received-message cap, `Transport::forget`, lobby invites | accepted |
| 0215 | Leaderboards and rich presence behind interfaces, offline backend (`engine-platform`); Steam backend calls reviewed and approved by the owner | accepted |
| 0220 | Real-time synth crate (lock-free commands, sample-accurate notes, generators, disk streaming), offline render with numeric checks, `audio-check` device run | accepted |
| 0221 | Game-made sounds (`SoundBank`, `bank:<name>`), synth commands from game systems (`SynthOutbox`), `SoundPitch` and event `pitch`, `Player::frame` | accepted |
| 0230 | Round worlds: `GravityWell` (summed point gravity), `SphereFluid`, `PlanetCharacter` with up from gravity, `MoveIntent` in core | accepted |
| 0231 | Navigation on round, changing worlds: cube-sphere cell grid per `NavSurface`, ground probing, `NavObstacle` stamps, crate `engine-nav` | accepted |
| 0232 | Many agents: capped search queue, shared goal searches, weighted A*, galloping smoothing, parallel steering, `Jobs::map_chunks_heavy` | accepted |
| 0233 | `GravityZone` (uniform gravity in a sphere, overrides wells) and `PlanetCharacter.climb_speed` (hover pack) | accepted |
| 0240 | `port_serde`: Rust serde types from C# [Serializable] classes and structs, following JsonUtility's rules | accepted |
| 0241 | `port_serde` on a real project: const and static initializers, expression-bodied properties, `external` types (also Unity value types) | accepted |
| 0260 | Fast Linux check on pull requests, full suite on main, `CI gate` required, no up-to-date rule; merge queue not available on a personal repository | accepted |
| 0270 | Scene edits cost the change: `SceneIndex`, indexed file and session edits with the whole-scene path as fallback, one write or world load per batch, lazy JSON positions | accepted |
| 0280 | Model textures get CPU-made mipmaps (linear-light color, vector normals, cut-out coverage kept) and 16x anisotropic filtering | accepted |
| 0281 | Cut-out and see-through materials from glTF alpha modes, double-sided materials; lazily built pipeline variants; see-through parts sorted back to front | accepted |
| 0282 | Particles computed on the GPU from game time alone (`ParticleEmitter`): no stored state, one draw per emitter | accepted |
| 0283 | Opt-in BC7 model textures (`TextureCompression`): ISPC encoder, every mip level, bounded per-user disk cache; RGBA8 where BC is missing | accepted |
| 0284 | Realistic render benchmark (`perf_realistic_scene`): 18M triangles, 257 materials, 99 2K textures, 3,200 movers; same scene buildable in Unity (`tools/unity-bench`) | accepted |
| 0285 | Single-pass stereo: both eyes in one multiview pass, shader multiview forms made from the normal sources, a pass per eye where not covered | accepted |
| 0286 | Camera shots during play: `Shots` requests (pose, size), read back without waiting or kept as `shot:<name>` screen images; drawn after the frame's views in one call, no screen UI; bounded at 8 | accepted |
| 0287 | `ScreenUiCutoff`: screen UI under a layer is neither drawn nor clicked while on (photo modes, cutscenes) | accepted |
| 0290 | Physics, audio, animation and XR are cargo features of `engine-agent`; the factory module moves to `examples/factory` with its benchmark, budgets and stability modes | accepted |
| 0300 | Mesh instances prepared on up to 8 scoped threads, chunk results merged in draw order; 0109 receiver test only for casters outside the views | accepted |
| 0301 | Mesh triangles put in vertex cache order at load (meshoptimizer, `lod` feature): same triangles, 12 percent less main pass GPU time | accepted |
| 0302 | Shadow maps skip back faces of one-sided materials, as the lit pass does; not byte-identical (thin slivers in contact shadows), chosen by the owner | accepted |
| 0303 | Mesh instance chunks prepared on rayon's long-lived pool; a sun map whose casters form one unbroken run of a draw's instances draws them in place instead of copying | accepted |
| 0304 | Static instances are uploaded from their prepare chunks with no merge copy (compact sun shadow copies tried, no gain on the PC, removed) | accepted |
| 0310 | Full physics stays on Rapier behind our own components: `Joint` (fixed, ball, hinge, slider, rope, spring; limits, motors), `CollisionLayers`, `ContinuousCollision`, `ExternalForce`, `ExternalImpulse` | accepted |
| 0311 | Game-owned physics bodies keyed by the game (`add_body`, `body_state`, ...) in the scene's Rapier world; `overlap`, `shape_cast`, `raycast_all` with layer masks, sorted results; `observe_overlap`, `observe_shape_cast` | accepted |
| 0312 | `CharacterPlaced`: game code places a character body for a while (Unity's controller switched off); each step moves the body to its `Transform`, no walking or gravity | accepted |
| 0320 | `Hidden` component: the renderer skips the entity's model, sprite, particles and lights until it is taken off; physics and scripts untouched | accepted |
| 0321 | `--title` flag on windowed runs: game binaries name their own window; default stays `Sproutyard - <scene>` | accepted |
| 0322 | `ScreenUiScale`: screen UI laid out for a reference size and scaled with the window (match width/height, expand, shrink); clicks mapped the same way | accepted |
| 0271 | Scripts pass component values directly instead of JSON text (`convert`: read plans, `patch`, text path as fallback and reference); turns skip unused work; script budgets | accepted |
| 0272 | Parent and child transforms: `ChildOf` (local placement, `Transform` stays world), placed at load and before and after physics, cycles refused, `entity_attach` | accepted |
| 0273 | Tests that pin what a value means (job operators against the interpreter, normal and metallic-roughness textures on pixels, grab reach, physics behaviour); normal maps were inverted and are fixed | accepted |
| 0274 | Status by feature in three levels with evidence (slice, usable, proven) in `STATUS.md`; `STATE.md` says "Landed" and points to it | accepted |
| 0330 | Roadmap to a full engine: packages with model tiers in `docs/ai/roadmap/`, numbers set aside per package, status lines instead of shared-file edits, UNVERIFIED.md by area | accepted |
| 0331 | First plan refresh, after Wave 0: a package's record stays under its package (nothing is copied into the shared files), pending parts are claimed as `ID: <part>`, seven packages added from what the finished ones found, queue page rewritten | accepted |
| 0332 | Second plan refresh, with 58 packages done: the queue is ranked by the target's measures without waiting for benchmark runs, Waves 1 and 2 queued as one list, kits and templates side by side, four packages added (AI-11, SCR-7, UI-9, TLS-16), queue page rewritten | accepted |
| 0333 | Third plan refresh: ten optional world modules reviewed (terrain, large worlds, crowds, hands, procedural motion, saves, mods, time, weather, sound); nineteen packages added, WLD-3, XR-3, SHP-7 and AST-12 corrected; rules, seams, order and the owner's open questions in `roadmap/modules.md`; modules meet through hooks in core and take detail from simulation anchors | accepted |
| 0334 | Fourth plan refresh: eleven packages for round worlds and worlds shaped by hand (WLD-15 to WLD-18, PHY-15, PHY-16, INP-7, REN-15, REN-16, AST-16, KIT-20); the owner chose round terrain (flat stays the default); a second world page and an input page; decision numbers lent by the XR, PLT, NET and SHP spares | accepted |
| 0335 | Fifth plan refresh: nine packages so round worlds match flat lands (NAV-7, PHY-18, WLD-19, WLD-20, REN-20, WLD-21, ANI-11, TLS-17, DOC-8) on `roadmap/round-worlds.md`; one engine scale scene as their proof; the last core, platforms and tools spares | accepted |
| 0705 | Command line parsed on a 16 MB thread (clap's debug frame is near 900 KB, Windows main stack 1 MB); `stack_budget` test runs the binary under a 1 MB stack | accepted |
| 0706 | Game shaders get per-frame values (`GameShaderFrame`, 16 vec4s, group 3 binding 9, both stages) and named light functions (`main_light_direction`, `main_light_color`, `main_light_shadow`, `sky_light`, `local_light_diffuse`) so a custom lighting model never reads `LightsU` | accepted |
| 0707 | The headset report counts frames the runtime showed late (its predicted display time skipped a period) and `--frame-list` lists each frame's interval, drawing time and display periods (bounded) | accepted |
| 0708 | `write_replacing_later`: crash-safe replacements inline by default, on one writer thread in windowed runs (on for the run, flushed before it returns), results read once and bounded | accepted |
| 0709 | Game shaders get 64 frame values instead of 16 (room for a list of up to 32 points); `FrameData::game_frame` is an `Option` (`None` draws as zero) | accepted |
| 0710 | Game shaders (rigid and skinned) draw both eyes in single-pass stereo through a multiview form made on the first stereo frame that needs it; a form that fails to compile falls back to a pass per eye | accepted |
| 0711 | Game shaders: `// @cull front` draws only back faces (inverted-hull outlines); `view.viewport` holds the target size in pixels (width, height, reciprocals) in both stages | accepted |
| 0712 | `write_made_later` takes a function that makes a background write's bytes on the writer thread (inline when background writes are off); its error or panic fails only that write | accepted |
| 0713 | `UiFontsReady` lists fonts the renderer loads (with their Basic Latin block and the sans fallback) while the first frame is prepared; the `UiFontDefault` font always; later loads counted as `late_fonts` | accepted |
| 0714 | Game shaders: `// @backdrop` puts an opaque shader's draws after every other opaque draw, so a sky dome's shader runs only where nothing covers it | accepted |
| 0715 | `Fonts::ready` bakes Latin-1 (U+0080 to U+00FF) as well as Basic Latin, so common signs and accents drawn in play load nothing | accepted |
| 0716 | `Jobs::later` hands one piece of work to background threads of its own and returns a `Later` taken on a later tick; it runs in the background only while frames are drawn (windowed and headset runs), inline everywhere else | accepted |
| 0717 | Made games use the menus kit: `TemplateDef.kits` is read, `game_make` writes a title scene (the entry scene) and a pause menu, two new tests, controls page tailored; starter digest moved | accepted |
| 0718 | A character starts each move at the controller's gap from fixed ground under it (`lift_to_gap`), so one placed on a floor no longer sinks through it; hashes of scenes that placed a character on a floor moved | accepted |
| 0719 | Fluids are an optional crate (`fluid` feature, off by default) of integer height-field columns: virtual-pipe flow, volumes in cm³, up to four density-ordered layers, a coarse world grid with fine tiles around simulated foci, ground and bodies through core hooks, state in per-chunk scene strings; packages PHY-5, PHY-7 to PHY-12, WLD-10 | accepted |
| 0720 | The engine's name lives in `brand.toml` read by `engine_core::brand`; `tools/rename-brand.sh` renames in one pass, crates carry the neutral prefix `engine-*`, a guard test finds stray old names, saved-file format tags stay | accepted |
| 0721 | Save capture copies by archetype (cost no longer grows with each registered type: 4 ms to 0.3 ms for a 4x factory) and the docs command builds the CLI reference on a 16 MB thread (Windows main-stack overflow); the compat and hygiene docs tests print status and stderr | accepted |
| 0722 | Stored game shaders (`GameShaders`) are built with their stereo, skinned and coverage forms when the store or targets change (inside warm-up for those stored before the first frame), not on first draw; coverage pipeline asked for only by cut-out parts | accepted |
| 0723 | Late pipelines are named (label, samples, formats, view mask; the first 32): `Renderer::late_pipeline_names` beside the count | accepted |
| 0724 | `RenderReady` (images, skinned): images loaded and the plain material's deforming pipelines made with the first frame, not on first draw | accepted |
| 0725 | Native Steam Frame controller profile (`valve/frame_controller_valve`, enabled by name when the runtime offers it); existing profiles stay as fallback | accepted |
| 0732 | Packaged games always carry `ui3d`, so a `UiPanel` scene passes `package.smoke` | accepted |
| 0728 | Windows VR packages carry `<game>.vrmanifest` so SteamVR can list and launch the game from the headset | accepted |
| 0727 | Native Steam Frame controller profile (`valve/frame_controller_valve`, enabled by name when the runtime offers it); existing profiles stay as fallback | accepted |
| 0725 | The tool and resource listings are pinned per group (`crates/engine-agent/tests/budgets/<kind>/<group>.txt`, measured size rounded up to 500, `SPROUTYARD_BLESS=1` writes them) so parallel packages stop colliding on one number; core, core lean and `resources/list` keep whole ceilings that need a decision to raise | accepted |
| 0729 | `UiRay` makes any entity a pointer for world panels (ray along its -Z, pressed by an input action), so controller lasers need no glue code | accepted |
| 0730 | `xr --create`: a panel of preset prompts pressed with controller lasers sends a prompt to the Studio agent bridge; the running world follows the edited scene file in place (`live_edit::follow`), reloading only when a change needs it | accepted |
| 0731 | Cameras kit (KIT-6): one script for follow, side-scroll, top-down, orbit and first person, moved once a tick and drawn smoothly by `FrameInterpolation`; shake and cuts by message; the kits area had no spare number left | accepted |
| 0733 | A script turn parses its own `self.state` on first use (an untouched state keeps its text, no parse or stringify); other entities' state is one shared read-only view per text | accepted |
| 0734 | Reference images made mostly of texture and alpha-test edges (`edges-*`, `surfaces`) are compared softened, same 1% limit | accepted |
| 0735 | Quests kit (KIT-13): quests are plain data in the log's `ScriptInit`, progress is one `report(key, n)` call or `quest` message, ordered quests ignore early progress, all state in script state so a save keeps it | accepted |
| 0740 | The headset fast-forward test asserts more than one tick per frame, not a count against speed 1 (runner speed decides how many fit the 4 ms share; the share is unit-tested); display-rate assertion and budgets unchanged | accepted |
| 0738 | Release 0.8.0 (not 0.2.0): version bump, dated changelog section, owner tags a green main commit and publishes the draft | accepted |
| 0737 | Kinematic floors at rest (and the ground a rider rides) are fixed for each character move, so characters walk on child and kinematic floors as on fixed ones (Rapier's controller dropped its slide push on kinematic surfaces) | accepted |
| 0736 | Mechanisms kit (KIT-4): switches, combiners and movers talk on named level channels sent as `signal` messages to entities tagged `mech`; a mover's pose is a pure function of its saved progress so riders are carried and saves continue | accepted |
| 0745 | The first tick of a stability run may take up to 120 s before it counts as a hang (load, setup and the first frame's pipeline builds; WARP with FXC on Windows runners); later ticks keep `hang_s` | accepted |
| 0746 | CI runs the tests in four cargo-nextest shares per system side by side (`--partition hash:k/4`, profile `ci`); the debug stability test runs its share of the modes (`SPROUTYARD_STABILITY_SHARD`); checks in their own job; Windows release stability in two; full run on `v*` tags and by hand | accepted |
| 0749 | `recolor_asset`: free hue, saturation, value, colorize and exact-swap recoloring of a PNG, `.gltf` or `.glb` (own non-core group `recolor`), tried before generating art | accepted |
| 0754 | A glTF position, normal or texture-coordinate accessor must be VEC3, VEC3 or VEC2; any other is refused before it is read (release builds read past the record) | accepted |
| 0760 | The `placed-assets` reference (checker floor texture) is compared softened like `surfaces`, same 1% limit | accepted |
| 0761 | The first-person rooms script ignores a second use of a thing that is already gone (a key taken twice in a tick no longer raises `script.no_entity`) | accepted |
| 0764 | The `world-clouds-ground` reference (hard cloud edges seen from below) is compared softened, same 1% limit | accepted |
| 0769 | Cloud sync deletes a local save only when the manifest it last synced with lists the deletion (and keeps a copy); a bad save request stops no other; a value that would not load again (NaN) is refused as `save.value`; settings and rebinds asked on the answer's tick are answered | accepted |
| 0766 | One shared `self.state` accessor finds its entity on `this`'s prototype chain; `convert::patch` reads each key once | accepted |
| 0767 | The script prelude is compiled to bytecode once per process and loaded by each host (one `unsafe` `Module::load`, bytes only from this process) | accepted |
| 0768 | Bulk draw copies are measured on the job pool from 2,048 copies a frame, grouped in frame order | accepted |
| 0770 | A headset run saves, keeps settings and bindings, lays mods and writes crash folders through the window's own `render::Live` | accepted |
