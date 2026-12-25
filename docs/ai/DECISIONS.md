# Decisions index

Files are in `docs/decisions/`; each starts with the line `# NNNN: Title`.

Numbers (decision 0330):

- 0001 to 0329: listed in [DECISIONS-1.md](DECISIONS-1.md). A workstream that already has a
  block keeps using it and adds its rows there (the editor: 0130 to 0139).
- 0330 to 0339: the roadmap plan and its refreshes; rows below.
- 0340 to 0704: roadmap packages. Each package's numbers are on its "Decisions" line in
  its page under `docs/ai/roadmap/` (blocks per area: [ROADMAP.md](ROADMAP.md), "Areas").
  They get no row here, so parallel packages never edit this file. Their index is the
  title lines: `grep -h "^# 03[4-9]\|^# 0[4-7]" docs/decisions/*.md`.
- 0705 and up: other new work. Take the next free number and add a row below.

| # | Decision | Status |
| --- | --- | --- |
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
| 0771 | A paid call reserves its estimate in the ledger under a lock and settles afterwards, failed calls included; a started job is taken up again for a day; one run per cache entry | accepted |
| 0773 | A running game draws on without what a frame cannot draw and tells it once; texture sides over 8,192 are refused or halved; engine calls count against a script's work budget; sounds with nothing in them are refused | accepted |
| 0776 | Cells, far views, string tables, fluid types and the files mods are judged against come through the file layer, so a packed game is the game its folder is; `files::list`, `own_read`; the guard covers the newer crates | accepted |
| 0779 | The offline platform hands its files to one writer thread; reads see what waits, a failed write is the next call's error, `CloudFiles::flush` waits, `sync_dir` flushes the cloud before its base | accepted |
| 0790 | STEP models from CAD planned as AST-17 to AST-23 (`roadmap/cad.md`, numbers 0791 to 0799); five kernels measured on made test files; the owner chose the engine's own crate started from stepmesh | accepted |
| 0820 | Crowds of individuals planned as NAV-8, NAV-9 and ANI-12 (`roadmap/crowd-lives.md`, numbers 0821 to 0829): own targets by capped searches, a shared nearby lookup, per-copy looks; rows keep their index, and a game tells a reused slot by an id it writes into the row | accepted |
| 0830 | Bodies built from shared parts planned as ANI-13 to ANI-18, FRM-9 and NAV-10 (`roadmap/bodies.md`, numbers 0831 to 0849): shape through a per-copy compute palette driven by engine values (no game vertex hook), parts welded to a body surface and drawn by indirect multi-draw, stepping for any stance, cards per class, rows in the air | accepted |
| 0831 | Shape channels in a crowd bake (ANI-13): up to 32 named channels of five kinds (length, girth, size, swell, turn) as bytes, a body section after the pose image, no morph weights | accepted |
| 0832 | The body table and the shaping pass (ANI-13): `BodyTable` of 65,535 bodies, never hashed or saved; a compute pass writes a palette per shaped copy, which look lane 3 points to on mesh instances | accepted |
| 0833 | A part library welded to a body surface (ANI-14): `place/variant` glTF files, `anim_bake_parts`, open edges take the surface's vertices exactly, weights blend over a band | accepted |
| 0834 | Bodies of many parts drawn in one multi-draw (ANI-14): `CrowdParts`, a variant byte per place in the body table, one joined library buffer, a counting sort by mesh and one indirect multi-draw per level | accepted |
| 0835 | Mid bodies draw reduced large parts and the surface for the rest (ANI-14): `large` per part, border-locked reduction at load, small parts left to the surface at mid | accepted |
| 0830 | Bodies built from shared parts planned as ANI-13 to ANI-18, FRM-9 and NAV-10 (`roadmap/bodies.md`, numbers 0831 to 0849): shape through a per-copy compute palette driven by engine values (no game vertex hook), parts welded to a body surface and drawn by indirect multi-draw, stepping for any stance, cards per class, rows in the air | accepted |
| 0836 | Feet step from speed, leg length and stance (`AnimGait`, ANI-15): gait from the Froude number with hysteresis, stride law quickened so no planted foot is left out of reach, front pairs carry less as stance rises and hang as arms past 0.8 | accepted |
| 0837 | The gait's state (`AnimGaitState`: gait, phase, feet) is a saved, hashed component like `HandPoseState`, so a snapshot resumes the same stride | accepted |
| 0810 | Eight players in large shared worlds planned as NET-17 to NET-24 (`roadmap/network-3.md`, numbers 0811 to 0819): a host with no slot, streamed poses with stated rounding, a server that keeps saves, big-world joins off the tick, sessions in a game, join codes for `serve`, one speed and slow peers, a big-world determinism run; what the code did, measured | accepted |
| 0815 | A late joiner's snapshot is copied on the tick, packed off it (deflate, `SYSNAPZ1`) and sent in 4 KiB parts paced to the link, with progress events | accepted |
| 0816 | The reliable layer resends a datagram at once when three later ones arrived, and says how many bytes wait for a peer | accepted |
| 0812 | Streamed values and poses: newest value only, poses in 1/8192 m and smallest-three rotation, amounts in 1/255, rounded once by the sender; a protocol version in the hello | accepted |
| 0813 | Frames go in three flushes in a row and only the hole a client reports is sent again; no round-trip sample after a resend | accepted |
| 0811 | A host that holds no slot (`host_plays`), so a server's eight slots all go to players; a full session refuses a hello | accepted |
| 0820 | Crowds of individuals planned as NAV-8, NAV-9 and ANI-12 (`roadmap/crowd-lives.md`, numbers 0821 to 0829): own targets by capped searches, a shared nearby lookup, per-copy looks; rows keep their index, and a game tells a reused slot by an id it writes into the row | accepted |
| 0800 | A closed water cycle planned as WLD-22 to WLD-25, PHY-19 and PHY-20 (`roadmap/water-cycle.md`, numbers 0801 to 0809): warmth a game holds, counted water in the air with rain into fluid, high ground and snow, ground water, ground carried by running water; all in the engine, rates from the game | accepted |
| 0847 | Place groups, cut limbs and worn layers in a part library (ANI-14): groups of two or four places, byte 255 nothing with `past` lists and a hole check, `@under`/`@over` worn parts fitted to the surface, `covers` | accepted |
| 0780 | rquickjs 0.15 (QuickJS 0.18); the engine runs promise jobs one at a time through one `unsafe` C call, as `drain_jobs` never ends for an endless `await` loop | accepted |
| 0781 | An Android manifest declares every configuration change its SDK knows: one it leaves out makes Android restart the activity, which hangs the app | accepted |
| 0782 | Release 0.9.0: version bump, dated changelog section, owner tags a green main commit and publishes the draft | accepted |
| 0863 | A fluid field can step in bands, one each tick (`FluidBands`): peak a quarter to a third, water exact, results differ | accepted |
| 0861 | The fluid body pass skips when the world has no fluid field and no `FluidVolume` (same bytes; with 200 resting bodies the module's extra cost over physics alone fell from 44 % to 0.6 % of instructions) | accepted |
| 0783 | GitHub's checks use one fixed Rust version, raised on purpose by one pull request; a hygiene test keeps every workflow on it | accepted |
| 0860 | Fine fluid tiles step on the calling thread below 4,096 fine cells a tick, on the pool from there; the same bytes either way | accepted |
| 0862 | Loaded fine fluid tiles keep the coarse flows saved under them, so the hash right after a load is the saved one | accepted |
| 0880 | Modules that have nothing to do skip building queries (`engine_core::present::any`); `Off` keeps its queries; animation and physics borrow `Rigs` and `ActionState` instead of copying them; joints are found by binary search. Same results | accepted |
| 0881 | Nine small faults from the critic notes fixed, each with a failing test first: tick length check, sprite frames of off entities, char-safe report cut, render scale under the texture limit, checked save lengths, slots shown from their backup, resampler steps across packets, spawner and camera-cut kit fixes | accepted |
| 0882 | State hashes write and hash the scene text once: no `json!` copy of every component, one SHA-256 pass shared by both hashes, `extract` asks only the types each archetype holds; 32x factory run 30% fewer instructions, same hashes | accepted |
| 0883 | Eight medium faults from the critic notes fixed, each with a failing test first: browser saves retried after a failed transaction, private notes left out of packages, unreadable settings and bindings kept, a failed refresh keeps its scenes, a broken scene gets an Undo card, piece references count as uses, prefabs know a game's components, the pool reads every licence text | accepted |
| 0884 | Sixteen medium crashes, hangs and unbounded loops from the critic notes fixed, each with a failing test first: tile map colliders left by a failed edit, broken maps and sweeps rebuilt every tick, huge radii and paths walked or allocated in full, terrain falloff overflow, NaN samples in the mixer, looping empty streams, failed sounds read every frame, a throwing `start` rerun, a full script heap resetting state, unbounded inboxes, a stuck loading screen, a damaged platform file, packaged `--replay` after chdir | accepted |
| 0885 | Checks that passed without looking fixed, each with a failing test first: perf changes from a zero base, `outputs_identical` for cases not compared, script errors and event counts past the capped log, scenarios that cannot fail, `same_as_start` on an empty path, `asset_compare` past five rows, tsc's exit code, unknown structure pieces, playtest lose events, `pool_verify` as strict as admission, prompt counts, the perf history fetch | accepted |
| 0886 | The last small medium faults from the critic notes, each with a failing test first: contact and hand events across a fresh restore, bound-field lookups, `MaterialTextures` with `game:` images, shots past the split-screen views, debug views with depth of field, HDR warm-up, timeline skip order, 16-bit glTF textures, the PNG pixel limit, schedules on off entities, the weapons kit's pool, deleted and scaled hands, excluded package links | accepted |
| 0865 | A fluid step leaves out dry neighbour chunks that water cannot reach this step (same bytes) | accepted |
| 0874 | A fluid face pulls by its depth up to the depth whose waves cross half a cell a step, so small cells over deep water stay bounded; nothing changes below it | accepted |
| 0876 | Faces at the seam of fine tiles count heads as level by the tiles' own threshold, so water at rest over a slope sleeps at both scales | accepted |
| 0891 | Ground that changes far from every player planned as WLD-28 (number 0892): one coarse write path shared with WLD-27 and PHY-19, a far store per unloaded tile in the state, folded in when the tile loads; anchor costs measured | accepted |
| 0864 | Calm water sleeps in a steady wind (`FluidWindRest`), and a field can turn the wind off its water (`FluidNoWind`) | accepted |
| 0910 | A SteamVR stand-in headset: a small C++ driver (worn headset, own 90 Hz clock, Index-style controllers, haptics back) played from an input-events script by `sproutyard standin` over local UDP; off unless the player's marker is fresh | accepted |
| 0772 | Agent operations refuse input fields they do not have; baking cells never replaces cell files unasked; read-only servers write only under `.sproutyard/`; `project_validate` is paged | accepted |
| 0920 | Places built on water planned as PHY-21 to PHY-25, NAV-11, NAV-12, ANI-19 and WLD-29 (`roadmap/water-towns.md`, numbers 0921 to 0929), later: long waves through one signed flow a face, a surge lean given by the game, hulls apart from colliders, ropes with strain, routes over platforms joined by bridges; what today's step does, measured | accepted |
| 0850 | engine-sdk exports what a game's own systems touch: `Transform`, `SimClock`, `TimeOfDay`, ids, save parts and migration steps, `ActionState` and the pointer ray, and (by feature) hands, hand poses and save modules; never `DeviceState` | accepted |
| 0851 | A game's systems read and dig the ground through the core seam, exported by engine-sdk; `GroundAccess::height_at_point` takes a point in space on flat and round ground | accepted |
| 0852 | engine-sdk exports the view and ray types, the body seam, and by `physics` the body components, game bodies and queries; physics makes `BodyForces` at start | accepted |
| 0853 | engine-sdk exports the fluid seam, which gains `flow` and `ledger`; an area of radius 0 is one cell, so exact volumes need no new form | accepted |
| 0854 | engine-sdk exports the sky and weather seams; `WorldWeatherAccess` gains `paint`, so a system writes a round world's weather | accepted |
| 0855 | engine-sdk exports the scatter seam as it is, and by `scatter` the scatter components | accepted |
| 0856 | engine-sdk exports, by `audio`, the sound request, play and stop calls and the sound components | accepted |
| 0774 | Material caches evict what recent frames did not draw instead of growing or emptying; a player's game, a web page and a network match keep no input recording unless asked | accepted |
| 0775 | Reliable streams have an identity, so a player can leave, crash and come back at one address; a host drops inputs no honest client sends; frames of any size arrive; Steam sends parts as its buffer drains; the HTTP platform remembers what the server has not confirmed | accepted |
| 0777 | Crowd fields finish while obstacles move; `OnStart` sounds start in later scenes and for spawned entities; displaced fluid is saved; prefabs and cells hold declared components; the start-up sweep removes only what the engine made | accepted |
| 0778 | Unity YAML, PSD and glTF node graphs are bounded; wrapped quoted strings read right; import `scale`/`up_axis` reach node placements; URP smoothness; importing again renews an asset whose files changed | accepted |
