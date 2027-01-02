# Session log

One row per session, newest last. Moved out of STATE.md (decision 0061). Read it only to
trace when something changed; git history has the details. Roadmap packages add no row
here: their status line in their roadmap page is their record (decision 0330).

Older rows, moved unchanged to keep each file under the doc size limit: before 2026-11-13
in [SESSION-LOG-1.md](SESSION-LOG-1.md), 2026-11-13 in [SESSION-LOG-2.md](SESSION-LOG-2.md),
2026-11-14 to 2026-11-30 in [SESSION-LOG-3.md](SESSION-LOG-3.md), 2026-12-01 to 2026-12-19 in
[SESSION-LOG-4.md](SESSION-LOG-4.md).

| Date | What changed | Commits |
| --- | --- | --- |
| 2026-12-22 | Whole-engine critical read: 53 serious findings, 36 shown by a run. First fixes (0769): cloud sync, save requests, NaN in saves, settings and rebinds asked on the answer's tick. |  |
| 2026-12-22 | Critical read, second fixes (0770): packaged VR games now save, keep settings and bindings, lay mods and write crash folders; tested on a simulated headset. |  |
| 2026-12-22 | Critical read, third fixes (0771): paid calls reserve their price first, failed ones count, unfinished jobs are taken up again. Decision rows 0001 to 0329 moved to DECISIONS-1.md. |  |
| 2026-12-22 | Critical read, crash fixes (0773): missing or oversized images, empty or cut sounds, runaway scripts, tiny scatters and looping timeline clips no longer end or hang a game. |  |
| 2026-12-22 | Critical read, package fixes (0776): packaged games find their world cells, translations, custom fluids and mods; `device-check` draws a packed game. |  |
| 2026-12-22 | Platform files off the game thread (0779): achievements, cloud files and scores are flushed by a writer thread. |  |
| 2026-12-23 | CAD import plan (0790): STEP models as assets planned as AST-17 to AST-23 on `roadmap/cad.md`; five STEP kernels tried on made test buildings and damaged files; the owner chose an own crate started from stepmesh. |  |
| 2026-12-24 | Crowds of individuals plan (0820): rows with places of their own, who stands near whom and copies that look like individuals planned as NAV-8, NAV-9 and ANI-12 on `roadmap/crowd-lives.md`. |  |
| 2026-12-24 | Bodies from shared parts plan (0830): shape per copy, bodies of many parts, stepping for any stance, full bodies with parts to touch, no hitch at first sight, far bodies and rows that fly planned as ANI-13 to ANI-18, FRM-9 and NAV-10 on `roadmap/bodies.md`. |  |
| 2026-12-24 | Bodies from shared parts plan (0830): shape per copy, bodies of many parts, stepping for any stance, full bodies with parts to touch, no hitch at first sight, far bodies and rows that fly planned as ANI-13 to ANI-18, FRM-9 and NAV-10 on `roadmap/bodies.md`. |  |
| 2026-12-24 | Shared worlds plan (0810): eight players beside a server, streamed poses, saves on a server, big-world joins, sessions in a game, join codes for `serve`, shared speed and slow peers planned as NET-17 to NET-24 on `roadmap/network-3.md`; snapshot sizes and 8-player input lag measured. |  |
| 2026-12-24 | Crowds of individuals plan (0820): rows with places of their own, who stands near whom and copies that look like individuals planned as NAV-8, NAV-9 and ANI-12 on `roadmap/crowd-lives.md`. |  |
| 2026-12-24 | Water cycle plan (0800): counted water in the air, warmth a game holds, snow, ground water and ground carried by running water planned as WLD-22 to WLD-25, PHY-19 and PHY-20 on `roadmap/water-cycle.md`. |  |
| 2026-12-22 | Dependency audit: wasmtime 48.0.11 to 48.0.12 (three advisories; the Winch one is not in our build). |  |
| 2026-12-22 | Script engine update for the audit (0780): rquickjs 0.15; hashes, saves and netplay compared with the version before. |  |
| 2026-12-22 | Critical read, fourth fixes (0772): agent calls refuse unknown fields, cell baking and crowd removal need an explicit yes to destroy, read-only holds everywhere, long answers paged. |  |
| 2026-12-23 | Android (0781): the manifest declares every configuration change, as a restarted activity hung the app; found by the device check on main. |  |
| 2026-12-24 | Fluid body pass skips without water (0861): a dry world with the fluid module costs 0.6 % over physics alone, was 44 %, same bytes. |  |
| 2026-12-24 | Few fine fluid tiles on one thread (0860): below 4,096 fine cells a tick the tiles skip the pool, 3 small tiles 0.75 to 0.51 ms a tick on four threads; large scenes unchanged. |  |
| 2026-12-24 | engine-sdk names for game systems (0850): Transform, SimClock, TimeOfDay, ids, save parts and migrations, ActionState and the pointer ray, hands by feature. |  |
| 2026-12-24 | engine-sdk ground seam for game systems (0851): height under a point on flat and round ground, edits, stores. |  |
| 2026-12-24 | engine-sdk bodies and view for game systems (0852): rays, body seam, game bodies and queries. |  |
| 2026-12-24 | engine-sdk water for game systems (0853): the fluid seam with flow and ledger, fluid components. |  |
| 2026-12-24 | engine-sdk sky and weather for game systems (0854), painting round worlds' weather too. |  |
| 2026-12-24 | engine-sdk scatter for game systems (0855). |  |
| 2026-12-24 | engine-sdk sound for game systems (0856). |  |
| 2026-12-22 | Critical read, memory fixes (0774): animated shader materials, many surface textures and input recordings no longer grow or reload for as long as a game runs. |  |
| 2026-12-24 | Fluid in bands (0863): `FluidBands` steps one band of chunk rows a tick; a moving 512 x 512 sea peaks at 8.3 ms, was 26.8. |  |
| 2026-12-22 | Critical read, online fixes (0775): bad or oversized inputs stop nobody, players can come back, large messages get through Steam, uploads made offline are repeated. |  |
| 2026-12-24 | Fluid load hash (0862): with fine tiles open, the hash right after a load, a late join or a rollback is the saved one; running results unchanged. |  |
| 2026-12-24 | Fluid surface easing (0867): the draw hook eases only meshes built on the latest tick, so a mesh that stops changing is not built a second time. |  |
| 2026-12-24 | Fluid surface wet box (0866): surface chunks work out corners and vertices only round their wet cells; same triangles, coarse surface about a third of its old cost round a pond. |  |
| 2026-12-24 | Fluid dry neighbours (0865): a coarse step leaves out dry neighbour chunks water cannot reach; same bytes, a pond in dry land steps 4 chunks instead of 16. |  |
| 2026-12-24 | Far stand-ins (0448) fixed: visited, untouched cells are no longer rebuilt; slopes keep their shading to a stand-in's edge; skirts face outward. |  |
| 2026-12-24 | Calm water in wind (0864): `FluidWindRest` lets water at rest sleep in a steady wind and wakes only where the held wind changed; `FluidNoWind` turns the wind off a field's water. Off by default. |  |
| 2026-12-24 | Fixed Rust version for the checks (0783): Rust 1.101 turned every pull request red; its four clippy findings are fixed and the workflows name one version. |  |
| 2026-12-24 | Fluid surface easing (0867): the draw hook eases only meshes built on the latest tick, so a mesh that stops changing is not built a second time. |  |
| 2026-12-24 | Fluid surface wet box (0866): surface chunks work out corners and vertices only round their wet cells; same triangles, coarse surface about a third of its old cost round a pond. |  |
| 2026-12-24 | Speed review, part 1 (0880): idle modules build no queries in a tick, and animation and physics stop copying rigs and actions. Allocations a tick fall by 52 to 99 percent, proof-game ticks are 13 to 30 percent faster, and results are the same. |  |
| 2026-12-24 | Bug review, part 1 (0881): nine small faults left open from the critic notes, each with a test that failed first: tick length, sprite frames, a panic after paid generation, render scale on wide screens, crafted saves, slots with a good backup, stream clicks, the spawner and camera-cut kits. |  |
| 2026-12-24 | Speed review, loading (0882): the final state hashes of a run copied every component and hashed the text twice; now once each. 32x factory run 1.0 s to 0.67 s, hashes unchanged. |  |
| 2026-12-24 | Bug review, part 2 (0883): eight medium faults from the critic notes, each with a test that failed first: lost browser saves, private notes in packages, overwritten settings, a refresh that lost scenes, a broken scene with no Undo, models called unused, prefabs refusing game components, licence gates that failed open. |  |
| 2026-12-24 | Bug review, part 3 (0884): sixteen medium crashes, hangs and unbounded loops from the critic notes, each with a test that failed first: tile maps, path sweeps, terrain radii, mixer NaN, streams, sound loads, script `start`, heap and inbox, model loader, platform file, packaged replay. |  |
| 2026-12-24 | Bug review, part 4 (0885): checks and reports that said all was well without looking, each with a test that failed first: perf compare and history, stability and scenario event counts, scenario tests, bench, asset compare, tsc, structure edits, playtest lose rule, pool verify, starter counts, perf history script. |  |
| 2026-12-24 | Bug review, part 5 (0886): fourteen small medium faults, each with a test that failed first: script contact carry, field lookups, surface textures, shot room, debug views, warm-up, timeline skip, glTF and PNG images, job schedules, weapons pool, hands, package excludes. |  |
| 2026-12-25 | Bug review, part 6 (0887): fourteen medium faults, each with a test that failed first: script async errors, sound limits, mixer, bulk shadows, XR teleport, physics tuning and finite numbers, port scan and enums, agent batches, prefabs, sound records, explain, claims. |  |
| 2026-12-25 | Bug review, part 7 (0888): three proposals made, each with a test that failed first and old files that still load: silent buses dropped at a scene change, recorded presses name their item, saves and checkpoints hold the scene folder (save format 3). |  |
| 2026-12-25 | Speed review, game shader materials (0902): materials found by a hash checked in full, not a text key built per material per frame. 540 materials over 40 distinct: 0.35 to 0.71 ms and 8,116 allocations a frame to 0.04 to 0.05 ms and none; pictures unchanged. |  |
| 2026-12-25 | Warm-up on several threads (0904): a big first frame (137 pipelines, 24 stored game shaders) on lavapipe with 4 cores went from about 21 s to about 8.6 s; same pipelines and picture; `Renderer::warming()` added. |  |
| 2026-12-25 | Speed review, frame lists (0903): measured refilling last frame's lists in place; at 150 entries a list it saves 17 to 21 us of a 134 to 173 us extract, so the code is unchanged. |  |
| 2026-12-27 | Draw order and one-pass eyes measured (0905, 0906): sorting opaque instances near to far made surfaces on one plane flicker, and one pass for both eyes was nearly twice as slow on a desktop card; neither is built. Scene changes (0919) measured on the same card. |  |
| 2026-12-24 | SteamVR stand-in headset (0910): `sproutyard standin` plays an input-events script (head, two controllers, buttons, worn) over local UDP into a stand-in driver; the C++ driver waits for review. |  |
| 2026-12-25 | Own-binary VR games (0911): `package` now marks a game with its own binary as VR from its scenes or settings, so it starts in the headset; a binary without `xr` says why it opens a window. |  |
| 2026-12-25 | Bug review, part 6 (0887): fourteen medium faults, each with a test that failed first: script async errors, sound limits, mixer, bulk shadows, XR teleport, physics tuning and finite numbers, port scan and enums, agent batches, prefabs, sound records, explain, claims. |  |
| 2026-12-22 | Critical read, wrong results (0777): crowds beside moving obstacles, tile seams, shadow spots, sounds in later scenes and across cells, fluid saves, declared components in prefabs and cells, a start-up sweep that keeps to its own folders. |  |
| 2026-12-22 | Critical read, importer fixes (0778): damaged files are refused instead of hanging, wrapped Unity strings, model scale on node placements, URP roughness, importing again renews changed assets. |  |
| 2026-12-25 | Fluid: water flowing into a coarse cell whose ground goes missing stops at the wall instead of a pull past i64 (debug builds panicked); the pull's size check is overflow-safe. Same hashes on every fluid example. |  |
| 2026-12-25 | Eight players in shared worlds: NET-17 to NET-20 built (a server takes no slot, streamed per-tick values, joins that don't stall, server saves); shared play refuses a world-cell anchor on a camera (0890); far ground changes planned as WLD-28 (0891); the Linux test job frees runner disk and prints it (0893). |  |
| 2026-12-25 | Far views: the walk between ticks reads ahead round the camera, so a moving camera no longer walks every tick (0448). Drawn frames unchanged. |  |
| 2026-12-25 | Controllers (0912): Index grip by force, trackpad press as `primary` on Vive and Windows MR, `xr.left.controller` / `xr.right.controller` family numbers set from the runtime's interaction profile; stand-in grip force follows squeeze. Paths checked against the OpenXR registry. | |
| 2026-12-25 | Controllers (0913): bindings for six more families (HP Reverb G2, Vive Cosmos, Vive Focus 3, Pico 4, Touch Plus, Touch Pro), each turned on only when the runtime offers its extension; paths checked against the OpenXR registry. | |
| 2026-12-25 | Controllers (0914): Steam Frame bumpers, right X and Y and left d-pad sides as new `xr:` inputs; paths from Valve's Steam Frame input page. | |
| 2026-12-25 | Packaged Escape and headset quit (0915): `package.keep_escape` reaches the packaged window (and its replays); `WindowControl.close` ends a headset session. | |
| 2026-12-25 | Start card (0940): "Made with Sproutyard" before a packaged game's first tick, in a window or a headset quad layer; any press skips it; `package.title_card: false` turns it off. | |
| 2026-12-26 | Close notice (0917): `CloseNotice` lets a game hear the window close (`window.close`) or the headset session ending, save, then close; times out. | |
| 2026-12-25 | Stand-in CI fix (0910): `fetch-openvr.sh` keeps a pinned header, retries downloads (503s from raw.githubusercontent failed the job), and CI caches `third_party/`. | |
| 2026-12-25 | Main red after #564: the weather budget test read an allocation count that is absent when nothing is allocated, and a 1 s lookup limit was too short under valgrind (20 s there only). |  |
| 2026-12-26 | Crowd cost on large areas (0826): closed-form open tiles, the tile graph made again only round moved obstacles, rows at their target arrive at once, `Jobs::map_chunks_when`, a save after a load keeps the pending graph. Own-target hashes move once. |  |
| 2026-12-26 | Many crowd rows in one call (0827): `add_rows_at`, `send_rows_each`, `engine.crowdAddMany`/`crowdSendMany`, `crowd_add` `points`, `crowd_send` `to_points`; all or nothing. |  |
| 2026-12-26 | Cost boxes painted only where they changed (0828): a moved box on 512 x 512 cells from 215 ms to 0.12 ms with 1,000 boxes; the tile graph is made again only round the cells whose cost changed. |  |
| 2026-12-26 | Crowd rows heed cost boxes (0829): shortcuts must be no dearer than the way they replace, and a road over a tile's edge is a doorway. Before, rows cut through mud and off roads. |  |
| 2026-12-26 | Pace of a crowd row (0950): `set_row_pace`, `engine.crowdPace`, times its kind's speed, saved and hashed only where it is not 1; the walk clip follows. |  |
| 2026-12-26 | Water and bridges on walking areas (0951): `NavWater` closes or dears cells by depth bands, `NavDeck` carries the way over them, `FluidAccess::surfaces`; still water costs its reads (0.2 ms a tick), waves change nothing once settled. |  |
| 2026-12-26 | Navigation saves note what changed since the last step (0952): an obstacle, cost box or link moved just before a save is told to routes on the loaded world's first tick too. |  |
| 2026-12-28 | Poses of crowd rows (0953): `set_row_pose`, `engine.crowdPose`, `crowd_look`'s `clip`; what a lying clip costs far cards is measured in the record. |  |
| 2026-12-28 | Round crowds step with 9 % fewer instructions (0954), and `scripts/crowd-step-cost.sh` counts them: the time budget that compared them with flat ones failed main on a faster runner with nothing slower. |  |
| 2026-12-28 | `// @still` (0955): a game shader whose `vertex` moves nothing keeps its contact shade; before, any opaque shader with a `vertex` was left out of the depth pass. |  |
| 2026-12-26 | Save delete (0916): `delete_request` / `engine.deleteSave` removes one slot's own files, never from a replay. | |
| 2026-12-26 | Scatter: `plant_many` and `occupied` on `ScatterAccess`; `near` follows its radius and `plant` computes only the new copy. Results of existing calls unchanged (0857). |  |
| 2026-12-27 | Many Hands (0980): a browser game with editable ground and running water; `engine-web` carries terrain and fluid. | |
| 2026-12-27 | Paper Boats (0982): six levels of water, lava and boats. Notices no crate shows (0981). Fixed: rims of ground edits (0983), meshes kept from the last scene (0984). | |
| 2026-12-27 | Lava that glows (0985); Paper Boats pours from a jug whose stream is seen, steadily, and says when a tool is used up. | |
| 2026-12-26 | Games keep running while minimized or covered (0970); `WindowBackground { pause }` stops them. Checked in an Xvfb window and on a simulated headset. |  |
| 2026-12-26 | A headset run that drew without input focus says so in `problems` (OpenXR gives controllers only to a focused session); `install.ps1` takes CI's driver artifact as unpacked (0910). Checked in SteamVR with the stand-in, dashboard off: both hands grab and throw, 5,400 frames, 1 late. `first_frame_ms` times the first frame's steps. |  |
| 2026-12-25 | Cells hook idle skip (0907): near cells kept while anchors and settings are unchanged, view and frame put in only on change; `engine-cells` example `stream_ticks` times the hook. Same hashes. |  |
| 2026-12-26 | Worlds built off the ticking thread (0909): `SceneBuild` runs a scene change's or a restore's inits on a named thread, the commit stays on the ticking thread; same hashes and recordings, panics and crash notes come back, a stopped build leaves no thread. | |
| 2026-12-26 | Loading off the frame in windows and headsets (0918): both loops build a scene change's or a save load's world on the build thread; the headset shows the loading card as a world-placed layer and resets its tick clock after; held save loads answer at the same tick. Gap around a change into the round world: window 1504 to 1087 ms, headset 1772 to 1248 ms (medians, lavapipe, debug). | |
| 2026-12-26 | Loading in steps (0919): a new world's uploads and pipelines come in under a 4 ms budget a frame, pipelines on a worker; save files read and migrated on the build thread, F9 too. Longest gap around a change (release, lavapipe, medians of five): window 920 to 41 ms (heavy), 191 to 21 ms (light); headset 905 to 46 ms, 231 to 44 ms; what is left is the first drawn frames on a software GPU. | |
| 2026-12-27 | Fixed: readers at the rim of a ground edit kept the old height (0983); meshes and images of the last scene stayed after a scene change (0984). | |
| 2026-12-27 | Eye gaze for headset games (0990): one function a frame, choices as ordinary actions, scripted eyes with `xr --gaze`. Same hashes. Never run with real eyes. | |
| 2026-12-25 | Engine sets fix the run order (0889): one game system reordered the engine's unordered systems; each group is now in a chained public set, in the old order, exported by engine-sdk; `schedule_order` test. | review-sched |
| 2026-12-25 | Scaled headset eyes (0901): a rig with a `ViewScale` no longer cuts hands and close ground away; eyes see in world metres as a window does, so near, far, shadow cascades, light slices and detail levels match it. Tests fail first on the old eyes. |  |
| 2026-12-25 | Stability timing runs (0900): a mode's `timing_runs` plays the measured run up to 9 times and judges each tick's fastest time, so load from elsewhere on a noisy machine stops failing tick budgets; runs that end at different hashes fail. |  |
| 2026-12-25 | Frame loop order measured (0908): ticking after submit gains nothing on a CPU-heavy and a GPU-bound scene, since the loop already overlaps the tick with GPU work; nothing built. |  |
| 2026-12-27 | Loading steps and a slow GPU (0919): uploads piled up behind the steps and the first drawn frame waited for them all (12.8 s on Windows' software adapter); a step now ends with a fence and nothing new starts until the GPU has passed it. |  |
| 2026-12-30 | Scatter draw cost: one bulk draw per model instead of per square; swaying items no longer make a GPU draw call per square (0858). |  |
| 2026-12-27 | Google Play: target `google-play` (0991) and Android's Back button, `keep_escape` and restart after closing (0992). bundletool accepts the bundle; no upload to Play Console was tried. | |
| 2026-12-26 | Scatter: `take_many` on `ScatterAccess`, one result per row, same state hashes as single takes (0857). |  |
| 2026-12-31 | Release 0.9.1 prep: version, dated changelog section, decision 0996. The tag and the publish are the owner's. |  |
| 2027-01-01 | Renderer: the game mesh sync no longer runs on frames where nothing it reads changed (1000). |  |
| 2027-01-01 | Android quick reopen (1001): a start inside the closed game's half second ends that process at once, both ends by signal; the device check restarts after the process ended and once more at once. |  |
| 2026-12-30 | `// @own_material` (0994): a game shader that sets every value reads none of the material's images and has no alpha test, so an opaque one settles its depth first. Software adapter, 24 planes nearest first: 303 to 135 ms. Not timed on a card yet. |  |
| 2027-01-01 | A new world's schedule is set up on the build thread (1005): first tick 1.9 to 2.4 ms before, 0.3 to 1.1 after. Scene change gaps timed on a desktop card (0919). |  |
| 2027-01-01 | Draw hooks get the named camera's eye in `bench`, the screenshot and frame tools, `window` and `xr` (1002). |  |
| 2027-01-01 | Scatter saves changed cells in groups instead of one part per cell, and `add_parts_first` (1003). |  |
| 2027-01-01 | A load parses the scene once (1004). |  |
| 2027-01-01 | Saves take less of the tick (1006): physics bytes are made on the save's thread and fluid text is shared. 4200 bodies: 4.8 to 1.1 ms. |  |
| 2027-01-01 | The Android Back key helper is left out of web builds, which have no window code: `cargo clippy -p engine-web --target wasm32-unknown-unknown -- -D warnings` is clean again. |  |
| 2027-01-01 | Full test pass recorded (proofs/test-pass.md): mutation sample of core, nav and net, tests for the real gaps, the weekly mutation run now compiles the join code. |  |
