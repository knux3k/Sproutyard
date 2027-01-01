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
- 0705 and up: other new work. Take the next free number and add a row below. Rows 0705 to
  0789 are in [DECISIONS-2.md](DECISIONS-2.md).

| # | Decision | Status |
| --- | --- | --- |
| 0330 | Roadmap to a full engine: packages with model tiers in `docs/ai/roadmap/`, numbers set aside per package, status lines instead of shared-file edits, UNVERIFIED.md by area | accepted |
| 0331 | First plan refresh, after Wave 0: a package's record stays under its package (nothing is copied into the shared files), pending parts are claimed as `ID: <part>`, seven packages added from what the finished ones found, queue page rewritten | accepted |
| 0332 | Second plan refresh, with 58 packages done: the queue is ranked by the target's measures without waiting for benchmark runs, Waves 1 and 2 queued as one list, kits and templates side by side, four packages added (AI-11, SCR-7, UI-9, TLS-16), queue page rewritten | accepted |
| 0333 | Third plan refresh: ten optional world modules reviewed (terrain, large worlds, crowds, hands, procedural motion, saves, mods, time, weather, sound); nineteen packages added, WLD-3, XR-3, SHP-7 and AST-12 corrected; rules, seams, order and the owner's open questions in `roadmap/modules.md`; modules meet through hooks in core and take detail from simulation anchors | accepted |
| 0334 | Fourth plan refresh: eleven packages for round worlds and worlds shaped by hand (WLD-15 to WLD-18, PHY-15, PHY-16, INP-7, REN-15, REN-16, AST-16, KIT-20); the owner chose round terrain (flat stays the default); a second world page and an input page; decision numbers lent by the XR, PLT, NET and SHP spares | accepted |
| 0335 | Fifth plan refresh: nine packages so round worlds match flat lands (NAV-7, PHY-18, WLD-19, WLD-20, REN-20, WLD-21, ANI-11, TLS-17, DOC-8) on `roadmap/round-worlds.md`; one engine scale scene as their proof; the last core, platforms and tools spares | accepted |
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
| 0814 | A server keeps its world in saves (`save_dir`, `save_every_s`, `load`) and a loaded world starts with no players (`forget_players`) | accepted |
| 0815 | A late joiner's snapshot is copied on the tick, packed off it (deflate, `SYSNAPZ1`) and sent in 4 KiB parts paced to the link, with progress events | accepted |
| 0816 | The reliable layer resends a datagram at once when three later ones arrived, and says how many bytes wait for a peer | accepted |
| 0812 | Streamed values and poses: newest value only, poses in 1/8192 m and smallest-three rotation, amounts in 1/255, rounded once by the sender; a protocol version in the hello | accepted |
| 0813 | Frames go in three flushes in a row and only the hole a client reports is sent again; no round-trip sample after a resend | accepted |
| 0811 | A host that holds no slot (`host_plays`), so a server's eight slots all go to players; a full session refuses a hello | accepted |
| 0820 | Crowds of individuals planned as NAV-8, NAV-9 and ANI-12 (`roadmap/crowd-lives.md`, numbers 0821 to 0829): own targets by capped searches, a shared nearby lookup, per-copy looks; rows keep their index, and a game tells a reused slot by an id it writes into the row | accepted |
| 0800 | A closed water cycle planned as WLD-22 to WLD-25, PHY-19 and PHY-20 (`roadmap/water-cycle.md`, numbers 0801 to 0809): warmth a game holds, counted water in the air with rain into fluid, high ground and snow, ground water, ground carried by running water; all in the engine, rates from the game | accepted |
| 0849 | A part library's atlas (colour, surface, normal, glow; factors baked in; cells with borders, six mip levels) and up to four material slots by way of drawing, one multi-draw each; file format `sproutyard.parts 2` (ANI-14) | accepted |
| 0848 | A part instance is the 4-byte index of its copy, read by the parts pipelines from the crowd instances in storage; the CPU still sorts by mesh in copy order (ANI-14) | accepted |
| 0847 | Place groups, cut limbs and worn layers in a part library (ANI-14): groups of two or four places, byte 255 nothing with `past` lists and a hole check, `@under`/`@over` worn parts fitted to the surface, `covers` | accepted |
| 0863 | A fluid field can step in bands, one each tick (`FluidBands`): peak a quarter to a third, water exact, results differ | accepted |
| 0861 | The fluid body pass skips when the world has no fluid field and no `FluidVolume` (same bytes; with 200 resting bodies the module's extra cost over physics alone fell from 44 % to 0.6 % of instructions) | accepted |
| 0860 | Fine fluid tiles step on the calling thread below 4,096 fine cells a tick, on the pool from there; the same bytes either way | accepted |
| 0862 | Loaded fine fluid tiles keep the coarse flows saved under them, so the hash right after a load is the saved one | accepted |
| 0890 | Shared play refuses a world-cell anchor on a camera: `Module::check_shared` and `Sim::begin_shared`, made on the first lockstep frame; one machine alone keeps it | accepted |
| 0893 | The Linux test job removes unused preinstalled toolchains before building and prints free disk before and after the tests; line tables stay | accepted |
| 0867 | A fluid surface eases without a second build: the draw hook eases only meshes built on the latest tick | accepted |
| 0868 | A fluid surface can hold while its water barely moves: `FluidSurfaceHold` rebuilds only past `mm` from what was drawn | accepted |
| 0866 | A fluid surface mesh is built round its wet cells only (same triangles) | accepted |
| 0870 | Blended game shaders read the opaque scene's depth with `// @scene_depth` and `scene_gap(p)`, in `tex3`'s place; a frame that draws one splits its world pass as soft particles do, one without costs nothing | accepted |
| 0872 | When only game shaders and soft particles read the scene's depth, one-pass stereo stays one pass: three multiview passes with both eyes' depth copy in a two-layer array; glass is REN-21 | accepted |
| 0871 | `FluidSurfaceEdge { fade_m, depth_tint }` fades a drawn fluid surface where it meets the ground through the scene-depth option, and may tint by the gap per pixel; surface ripples are an irregular set that fades with the pixel's footprint | accepted |
| 0880 | Modules that have nothing to do skip building queries (`engine_core::present::any`); `Off` keeps its queries; animation and physics borrow `Rigs` and `ActionState` instead of copying them; joints are found by binary search. Same results | accepted |
| 0881 | Nine small faults from the critic notes fixed, each with a failing test first: tick length check, sprite frames of off entities, char-safe report cut, render scale under the texture limit, checked save lengths, slots shown from their backup, resampler steps across packets, spawner and camera-cut kit fixes | accepted |
| 0882 | State hashes write and hash the scene text once: no `json!` copy of every component, one SHA-256 pass shared by both hashes, `extract` asks only the types each archetype holds; 32x factory run 30% fewer instructions, same hashes | accepted |
| 0883 | Eight medium faults from the critic notes fixed, each with a failing test first: browser saves retried after a failed transaction, private notes left out of packages, unreadable settings and bindings kept, a failed refresh keeps its scenes, a broken scene gets an Undo card, piece references count as uses, prefabs know a game's components, the pool reads every licence text | accepted |
| 0884 | Sixteen medium crashes, hangs and unbounded loops from the critic notes fixed, each with a failing test first: tile map colliders left by a failed edit, broken maps and sweeps rebuilt every tick, huge radii and paths walked or allocated in full, terrain falloff overflow, NaN samples in the mixer, looping empty streams, failed sounds read every frame, a throwing `start` rerun, a full script heap resetting state, unbounded inboxes, a stuck loading screen, a damaged platform file, packaged `--replay` after chdir | accepted |
| 0885 | Checks that passed without looking fixed, each with a failing test first: perf changes from a zero base, `outputs_identical` for cases not compared, script errors and event counts past the capped log, scenarios that cannot fail, `same_as_start` on an empty path, `asset_compare` past five rows, tsc's exit code, unknown structure pieces, playtest lose events, `pool_verify` as strict as admission, prompt counts, the perf history fetch | accepted |
| 0886 | The last small medium faults from the critic notes, each with a failing test first: contact and hand events across a fresh restore, bound-field lookups, `MaterialTextures` with `game:` images, shots past the split-screen views, debug views with depth of field, HDR warm-up, timeline skip order, 16-bit glTF textures, the PNG pixel limit, schedules on off entities, the weapons kit's pool, deleted and scaled hands, excluded package links | accepted |
| 0865 | A fluid step leaves out dry neighbour chunks that water cannot reach this step (same bytes) | accepted |
| 0887 | More medium faults and agent tool faults from the critic notes, each with a failing test first: async hooks and unhandled rejections, decoded sound size and cache, buses without a mix, `no_shadows` copies in lamp maps, teleport on scaled rigs and round worlds, tuning of new bodies, non-finite solver numbers, port scan cost and enum guesses, `ops_call` in batches, prefab files on refusal, `sfx_make` records, `observe_explain` unknowns, exclusive claims | accepted |
| 0888 | Three proposals of 0887, options chosen by the coordinator: a bus the new mix does not name is dropped once silent (its voices move to `master`); a recorded screen press names its item (`ui.screen.item`) so a replay in another language presses it; snapshots and checkpoints hold the scene folder (save format 3, `scene_folder`; formats 1 and 2 load in the start folder) | accepted |
| 0874 | A fluid face pulls by its depth up to the depth whose waves cross half a cell a step, so small cells over deep water stay bounded; nothing changes below it | accepted |
| 0875 | A fluid focus can keep tiles open only a chosen distance past its radius (`FluidFocusKeep`) | accepted |
| 0896 | Faces at the seam of fine tiles count heads as level by the tiles' own threshold, so water at rest over a slope sleeps at both scales | accepted |
| 0897 | Ground changes are numbered (`GroundLog`, `GroundChanges`), so the water and navigation read a change made after their step in the same tick | accepted |
| 0887 | More medium faults and agent tool faults from the critic notes, each with a failing test first: async hooks and unhandled rejections, decoded sound size and cache, buses without a mix, `no_shadows` copies in lamp maps, teleport on scaled rigs and round worlds, tuning of new bodies, non-finite solver numbers, port scan cost and enum guesses, `ops_call` in batches, prefab files on refusal, `sfx_make` records, `observe_explain` unknowns, exclusive claims | accepted |
| 0891 | Ground that changes far from every player planned as WLD-28 (number 0892): one coarse write path shared with WLD-27 and PHY-19, a far store per unloaded tile in the state, folded in when the tile loads; anchor costs measured | accepted |
| 0864 | Calm water sleeps in a steady wind (`FluidWindRest`), and a field can turn the wind off its water (`FluidNoWind`) | accepted |
| 0899 | Water depth at many points in one call (`FluidAccess::depths`), the same bits as `sample` | accepted |
| 0902 | Game shader materials are found by a `u64` hash of shader name, parameter bits and texture names, every hit checked in full, instead of a text key made per material per frame; slots name (hash, id); eviction unchanged | accepted |
| 0904 | Warm-up builds its wanted pipelines and stored game shaders on scoped worker threads (cores minus one, at most six: about 10 MB of peak memory each, no gain past the cores), listed in a fixed order and kept in their named slots; late pipelines stay on one thread; `Renderer::warming()` for a future loading view | accepted |
| 0907 | The cells hook keeps its near cells (wanted, kept, read-ahead ring and order) while the anchors' places and reach, the cell side and the face grids are the same, and puts `CellView` and `CellFrame` in only when they change; standing 31 to 23 us a run, same hashes | accepted |
| 0909 | A scene change's or a restore's world can be built off the ticking thread: `Sim::begin_scene_change` / `begin_restore` run a `Send` `SceneBuild` (shared `Arc<Registry>`, every init) on a named 64 MiB thread, `poll_build` commits on the ticking thread; no tick meanwhile; panics and thread notes (`ThreadCarrier`) come back; the init promise in `Module::init` | accepted |
| 0901 | A headset rig with a `ViewScale` places its eyes by the scale without putting it in the view matrix, so eye depth is in world metres as in a window and the planes, cascades, light slices and detail levels `ViewScale` scaled stay right | accepted |
| 0900 | A stability mode's optional `timing_runs` (1 to 9) plays the measured run again from fresh loads and judges the p99 of each tick's fastest time against the same budgets; differing hashes fail as `timing_runs_differ`; each run's p99 and max stay in the result | accepted |
| 0903 | The frame's lists stay new each frame: refilling last frame's lists in place would save about 0.02 ms and 64 allocations a frame at 150 entries a list, under the 0.05 ms worth a second way to extract | accepted |
| 0905 | Opaque instances keep frame order inside a draw: near to far saved up to 11 % of one scene's main pass but let the camera pick which of two surfaces on one plane shows (flicker), and kept exact it saved nothing; `coplanar_order` holds the property | accepted |
| 0906 | The headset keeps a render pass per eye: drawing both eyes in one multiview pass gave equal pictures but took 3.1 ms against 1.6 ms on a desktop card at 2480x2480 per eye, and saved no CPU time | accepted |
| 0908 | The window and OpenXR loops keep their order: ticking after submit was measured (bench and window, lavapipe) and gains nothing, since the next frame's ticks already run while the GPU draws; `bench --in-flight 2` measures the overlap | accepted |
| 0878 | A wide sea takes the wind's tilt at once and reads its held wind less often (`FluidWindSettle`) | accepted |
| 0879 | A fluid step copies only the chunks of a strip it steps | accepted |
| 0894 | A fluid field can rest by a switch (`FluidRest`) and stay drawn | accepted |
| 0898 | Coarse ground under a wide field is read tile by tile, on the pool, heights only | accepted |
| 0961 | A ground tile file is opened once, without asking first whether it is there | accepted |
| 0895 | A body resting under water sleeps: the lift goes to physics as a steady force (`BodyForces::steady`) that does not wake it | accepted |
| 0960 | Nearly still coarse water fades to rest on fields that ask for it (`FluidSettle`) | accepted |
| 0910 | A SteamVR stand-in headset: a small C++ driver (worn headset, own 90 Hz clock, Index-style controllers, haptics back) played from an input-events script by `sproutyard standin` over local UDP; off unless the player's marker is fresh | accepted |
| 0912 | Index grip binds to its force (not finger curl); Vive and Windows MR `primary` is the trackpad press (Vive loses `thumbstick_click`); `xr.left.controller` / `xr.right.controller` hold a stable controller family number (`engine_xr::controller`) | accepted |
| 0913 | Bindings for HP Reverb G2, Vive Cosmos, Vive Focus 3, Pico 4, Touch Plus and Touch Pro (`EXTENSION_PROFILES`), each suggested only when the runtime offers its extension; Touch layout; listed by `xr --probe` | accepted |
| 0914 | New `xr:` inputs `bumper`, `button_x`, `button_y`, `dpad_left`, `dpad_right`, bound on the Steam Frame (bumpers both hands, right X/Y, left d-pad sides); 0 elsewhere | accepted |
| 0916 | Game code deletes a save slot with `delete_request` (`engine.deleteSave`): only that slot's file, backup and parts in the save folder, the name checked first; no slot deletes nothing; a run fed a recording or input file refuses (`save.not_live`); answer is `save.slot.<slot>` going to 0 | accepted |
| 0911 | A game with its own binary plays in the headset: `Game.vr` comes from `package.features` or an `XrRig` in its scenes; a binary built without `xr` opens a window and says why | accepted |
| 0915 | `package.keep_escape` keeps Escape for a packaged game (manifest key only when set; own-binary packages too); the headset loop ends the session on `WindowControl.close` | accepted |
| 0918 | Windows and headsets keep their frames while a scene change or a save load builds: one `SceneLoading` (building, then uploading) in both loops; the headset holds changes, shows the `LoadingCard` as a world-placed quad layer (`QuadLayer` from 0940's card), runs no tick and resets its tick clock after; `SaveHost::hold_loads` answers at the same tick; a close waits for the build | accepted |
| 0919 | A new world comes in a few milliseconds a frame: `Renderer::prepare_step` (4 ms `STEP_BUDGET`, one unit always) uploads and builds behind the card, pipelines on one owned worker thread in the usual order, a `Ready` frame draws the world under the card; held save loads and F9 read and migrate the slot on the build thread (`Sim::begin_restore_read`, `RestoreFor`) and answer at the same tick | accepted |
| 0940 | A packaged game opens on a skippable "Made with Sproutyard" card (window, or a headset quad layer); no tick under it, it holds while first models stream in; `package.title_card: false` turns it off | accepted |
| 0917 | `CloseNotice { wait_ms }`: a scene that has it hears the window's close (and a headset runtime ending the session) as the recorded action `window.close`, saves and closes itself with `WindowControl.close`; the window closes anyway after the wait (100 ms to 10 s) or a second ask; without it, closing is at once as before | accepted |
| 0980 | The web build carries terrain and water; `games/many-hands`, a time-loop garden for a browser, proves both, with touch drawing and days replayed from recorded samples | accepted |
| 0981 | `THIRD-PARTY.txt` also carries notices no crate folder has at its top: C code inside crates, crates published without a license text, the Rust standard library, and where MPL sources are | accepted |
| 0982 | `games/paper-boats` proves three fluids in one field, bodies carried by them, and a meeting turned into ground, in a page | accepted |
| 0985 | A fluid type may `glow`: drawn opaque with a dark crust and bright cracks that move with its flow, its share packed in the alpha of the surface's vertex colours | accepted |
| 0986 | `JobImages` shows arrays of an entity's `JobData` as `game:<name>` images, built at render time from what a job last wrote | accepted |
| 0987 | `games/fluid-lab` proves a whole particle fluid in one job, drawn from job images, in a page | accepted |
| 0983 | A ground edit lists the ground its vertices shape, one cell past them on each side, so water, paths and plants beside a hole read it again; state hashes of runs that edit ground beside water or paths change | accepted |
| 0984 | Game meshes and images take their versions from one count per process, so a renderer never mistakes the next scene's mesh for the last one's | accepted |
| 0991 | `google-play` package target: an app bundle made by bundletool, refused below target SDK 36 or without 16 KB page support, with a checklist of what the owner must still give; licences go into Android apps | accepted |
| 0992 | Back is Escape on Android, `keep_escape` counts there, made games with menus keep Escape, and a closed game ends its process so it can start again | accepted |
| 0869 | A coarse fluid field reads streamed ground finely: `GroundAccess::coarse_heights` blends the coarse heights for readers as coarse as the step | accepted |
| 0920 | Places built on water planned as PHY-21 to PHY-25, NAV-11, NAV-12, ANI-19 and WLD-29 (`roadmap/water-towns.md`, numbers 0921 to 0929), later: long waves through one signed flow a face, a surge lean given by the game, hulls apart from colliders, ropes with strain, routes over platforms joined by bridges; what today's step does, measured | accepted |
| 0970 | A game keeps ticking while its window is minimized or covered; `WindowBackground { pause }` makes it stop | accepted |
| 0850 | engine-sdk exports what a game's own systems touch: `Transform`, `SimClock`, `TimeOfDay`, ids, save parts and migration steps, `ActionState` and the pointer ray, and (by feature) hands, hand poses and save modules; never `DeviceState` | accepted |
| 0851 | A game's systems read and dig the ground through the core seam, exported by engine-sdk; `GroundAccess::height_at_point` takes a point in space on flat and round ground | accepted |
| 0852 | engine-sdk exports the view and ray types, the body seam, and by `physics` the body components, game bodies and queries; physics makes `BodyForces` at start | accepted |
| 0853 | engine-sdk exports the fluid seam, which gains `flow` and `ledger`; an area of radius 0 is one cell, so exact volumes need no new form | accepted |
| 0854 | engine-sdk exports the sky and weather seams; `WorldWeatherAccess` gains `paint`, so a system writes a round world's weather | accepted |
| 0855 | engine-sdk exports the scatter seam as it is, and by `scatter` the scatter components | accepted |
| 0856 | engine-sdk exports, by `audio`, the sound request, play and stop calls and the sound components | accepted |
| 0857 | Scatter: many copies planted in one call with a spacing check, a cheap "is this spot taken", and searches that follow their radius | accepted |
| 0858 | Scatter: drawn as one bulk draw per model (closed at 2048 copies), not per square | accepted |
| 0857 | Scatter: many copies planted or taken out in one call, with a spacing check, a cheap "is this spot taken", and searches that follow their radius | accepted |
| 0774 | Material caches evict what recent frames did not draw instead of growing or emptying; a player's game, a web page and a network match keep no input recording unless asked | accepted |
| 0775 | Reliable streams have an identity, so a player can leave, crash and come back at one address; a host drops inputs no honest client sends; frames of any size arrive; Steam sends parts as its buffer drains; the HTTP platform remembers what the server has not confirmed | accepted |
| 0777 | Crowd fields finish while obstacles move; `OnStart` sounds start in later scenes and for spawned entities; displaced fluid is saved; prefabs and cells hold declared components; the start-up sweep removes only what the engine made | accepted |
| 0778 | Unity YAML, PSD and glTF node graphs are bounded; wrapped quoted strings read right; import `scale`/`up_axis` reach node placements; URP smoothness; importing again renews an asset whose files changed | accepted |
| 0990 | Eye gaze reaches only the game's one function (`EngineBuilder::eye_gaze`), each headset frame: it shows shader values and presses ordinary actions; never in state, recordings, saves, logs or the network; off until the player's `xr.eye_gaze`; scripted by `xr --gaze` | accepted |
| 0950 | A crowd row has a pace, times its kind's speed: state only where it is not 1, set by one cheap call; routes do not read it | accepted |
| 0951 | Walking areas read water depth in bands (`NavWater`), settling so waves change nothing; `NavDeck` stands in for the ground under a bridge | accepted |
| 0952 | A navigation save notes the obstacles, cost boxes, links and marks that changed since the last step, so a loaded world tells routes of them as the one that ran on | accepted |
| 0953 | A crowd row can hold a pose, a clip of its bake and a facing (lying asleep, sitting): drawing only, saved with the row | accepted |
| 0954 | A round grid finds a point's cell from a hint, not a halving search; the instructions of a flat and a round crowd's steps are counted, in place of one's share of the other's time | accepted |
| 0955 | A game shader whose `vertex` function moves nothing says `// @still`: it stays in the depth passes (contact shade, `scene_gap`) and casts through the standard shadow pipeline; a position it writes is put back | accepted |
| 0889 | The engine's systems run in public sets chained inside each stage (`InputSet`, `LogicSet`, `EffectsSet`, ...) in the order they ran before, so a game's system no longer reorders them; a game system that names no place runs after its stage's last engine set; `Sim::system_order` | accepted |
| 0962 | Fine water closes into the coarse field when its ground unloads | accepted |
| 0963 | A fluid step's instructions are counted; change marks only where they are read | accepted |
| 0964 | A game mesh gets the shape it hides others by only when an entity draws it under `OcclusionCulling`; `GameMesh::fixed_detail` keeps the renderer from simplifying it, set by fluid surfaces | accepted |
| 0965 | Under `FluidSettle` a fine tile where next to nothing flows stands still, its state saved; films under 1 mm do not count toward its level | accepted |
| 0966 | Drawn fluid chunks and fine tiles of a flat field share the heights of their rims, held or not; a tile hangs a skirt only where it cannot meet the coarse water | accepted |
| 0967 | A body a stream drags along its bed stays awake however slowly it goes (over 5 mm/s); corrects 0895 | accepted |
| 0993 | A crowd can draw its mid copies from a second, coarser part library (`CrowdMidParts`): a row of its own per body names the variants, and limbs the first row ends stay ended (ANI-14) | accepted |
| 0996 | Release 0.9.1: version bump, dated changelog section, the owner tags a green main commit and publishes the draft | accepted |
| 1000 | Renderer: the game mesh sync is skipped while the mesh store, model cache, occlusion setting and drawn names are unchanged | accepted |
| 1001 | Android: a start inside the closed game's half second ends that process at once, and both ends are a signal, not `exit` | accepted |
| 0994 | `// @own_material`: a game shader that makes the whole material starts from the instance's numbers, reads none of the material's images and is not cut by its alpha cutoff, so hidden pixels cost little | accepted |
| 1005 | A changed-to or restored world's schedule is made and set up (queries, run order) where the world is built, so its first tick no longer does it; `add_systems` and `Local`s run on the build thread like `init` | accepted |
| 1002 | Draw hooks and other view-only work get the eye of the camera the frame is drawn from (`extract_for`); without a name, the window's camera, not the lowest id | accepted |
| 1003 | Scatter saves changed cells in at most 64 parts per scatter (older one-cell parts still load); `Registry::add_parts_first` | accepted |
| 1004 | A load hands its parsed scene to the world instead of writing it to text and parsing it again; the public text paths stay | accepted |
| 1006 | A save holds a reference to the physics state and its bytes are made on the save's thread (`Module::save_later`, copy on write); fluid state lists hold `SharedText`, a string that copies by reference | accepted |
