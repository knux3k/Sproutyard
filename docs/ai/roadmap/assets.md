# Roadmap: assets, import and generation (AST)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0540 to 0564 (spare: none; AST-16 took
0564 and holds one number lent by SHP, decision 0334).

## Area rules

- ASSETS-AND-LICENSES.md is normative. The lookup order stays: project files, owned
  library, CC0 pool, online CC0 sources, generation last. An asset with an unknown licence is
  refused until a person declares it; a licence that forbids use in other engines is
  refused. Nothing from an owned library, a paid pack or a private project may enter this
  repository, the assets pool, a test fixture, a log or a pull request: not files, names,
  hashes or paths.
- Test fixtures are files this project made or CC0 files with their source recorded in
  `examples/assets/LICENSE.md` (or the pool's own records). Keep them small.
- Spending rules are in GENERATION.md: caps set by the project owner, cached results never
  paid twice. A new paid provider needs the owner. Local model generation is not planned
  now (owner's choice).
- Loaders live in `crates/engine-assets/src/lib.rs` (`load_model`, `load_gltf`,
  `load_image`), importers in `crates/engine-import/src/`, generation in
  `crates/engine-generate/src/`, the pool in `crates/engine-pool/src/`.
- Parsers of outside files never panic and never allocate without a bound taken from the
  file size (TLS-8 fuzzes them). A new decoder dependency needs a licence check (TLS-13) and
  must be safe Rust; a C library needs the owner's review first.
- Loading must not change what a tick computes: a model that arrives late changes pixels,
  never the state hash.

## AST-1 Asset hot reload

- Status (AST-1): done 2026-12-02, PR 139, level usable, OWN-4 pending
- Proof (AST-1): `cargo test -p engine-cli --test asset_reload` (texture and model swapped on disk: screenshot changes after `assets_reload`, `state_hash` same, `TriMesh` raycast 4.5 m to 5.0 m, broken files keep old picture and collider); stability mode `agent-asset-reload` (reload every step, ~130 reloads, heap growth 0.0 MiB); Linux cloud machine, software GPU.
- Unchecked (AST-1): `--watch` in a real window (`run`, `edit`; OWN-4) and a reloaded sound by ear; reloads of fonts, action maps, rigs and `.wgsl` files have no test of their own.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: fast iteration in the editor application and for agents.
- Decisions: 0540, 0541.
- Touches: caches in the assets crate and the renderer, `crates/engine-audio/src/bank.rs`,
  `crates/engine-agent/src/session.rs`, a new operation.

**Why.** After changing a texture, model or sound, the only way to see it is to restart the
run. Only scripts (`script_reload`) and jobs (`jobs_reload`) reload today.

**Build.** Operation `assets_reload` for a live session: given paths, or "everything that
changed on disk", re-read images, models (meshes, skins, clips), sounds, fonts, action maps
and shader files, and re-resolve every user (GPU textures, mesh buffers, colliders built
from a model, animation rigs). `sproutyard run` and `sproutyard edit` get a watch option
that calls it. The world state is kept; a file that fails to load keeps the old version and
reports the error. Not available in packaged games.

**Done when.** A session test swaps a texture and a model on disk, reloads, and the next
screenshot hash changes while `state_hash` does not; a broken file leaves the session
drawing the old asset; a `TriMesh` collider follows its reloaded model; memory after 100
reloads is flat (stability mode).

## AST-2 Importers against real-world files

- Status (AST-2): done 2026-12-13, PR 445, level usable
- Proof (AST-2): corpus of 1,781 files from 7 sources (`python3 -I tools/corpus/fetch.py <dir>`, then `SPROUTYARD_CORPUS=<dir> SPROUTYARD_REQUIRE_CORPUS=1 cargo test -p engine-import --test corpus`, 2 s): 0 failures, 83 refusals listed in `corpus-known.txt`; `committed_real_world_fixtures_import`; nightly `.github/workflows/corpus.yml`; Linux cloud machine.
- Unchecked (AST-2): nightly run on GitHub; FBX 6.x (215 files, refused) and big-endian FBX; glTF KHR_animation_pointer; no check that a model looks right, only sane numbers.
- Tier: Sonnet. Size: M. Wave: 1. Escalate importer bugs that need a design change.
- Needs: none.
- Decisions: 0542.
- Touches: tests and fixtures for `crates/engine-import/src/fbx/mod.rs`, a nightly job.

**Why.** UNVERIFIED.md: FBX conversion has only seen files written by two tools; the Unity
prefab reader only hand-written files; the Unreal path nothing real.

**Build.** A corpus of CC0 files from different authors and exporters, fetched by a script
from the CC0 sources the pool already uses (not committed when large; cached by hash): FBX
in binary and text form with skins, blend shapes and several animation takes; glTF with
each feature the loader claims. A nightly job imports every file and checks invariants: no
panic, finite bounds, normalised skin weights, clip lengths, material slots. Each failure
becomes a small committed fixture plus a fix or an UNVERIFIED line.

**Done when.** The corpus has at least 100 files from at least five sources; the job is
green or every red file has an issue line in the proofs file; the UNVERIFIED lines about
FBX sources are rewritten to say exactly which exporters are covered.

**Not in this package.** Owned or paid packs (owner session, results reported as counts
only).

## AST-3 Unity content: more of a project

- Status (AST-3): done 2026-12-14, PR 463, level usable
- Proof (AST-3): `cargo test -p engine-cli --test unity_import` on a hand-made project (scene within tolerance of `examples/reference/unity-yard.png`, `ChildOf` placed by the engine; linked prefab keeps parents and overrides; the converted controller drives the knight through the 6 transitions of the hand-written graph at the same ticks; clip, sound, PSD, HDR, per-kind counts); `engine-import --test prefab` (native file reproduces every flat transform); unit tests for clips, controllers, masks, PSD; Linux cloud container, lavapipe.
- Unchecked (AST-3): a project made in Unity itself; hardware GPU; skinned clips on an imported FBX character; Windows (CI).
- Tier: Opus. Size: L. Wave: 2.
- Needs: CORE-4 (prefabs), CORE-3 (children), ANI-2 for controllers.
- Decisions: 0543, 0544, 0545.
- Touches: `crates/engine-import/src/unity.rs`, `prefab.rs`, `unity_yaml.rs`.

**Today.** Packages and project folders import without the other engine installed: models
(FBX to glTF with skins, blend shapes and the first animation layer), textures, text
materials for the built-in and both scriptable pipelines, prefabs flattened to entities.
Not read: animation clip files, animator controllers, scene files, audio, layered image
formats, binary-serialised assets.

**Build.** Prefabs keep their hierarchy (`ChildOf`) and become native prefab files; scene
files become scene JSON (placement, models, colliders, lights, cameras; scripts are listed
for `port_scan`); transform-curve animation clips become glTF clips; controllers become
animation graphs; audio is copied with its settings; layered and floating-point images are
decoded. Each unsupported thing is reported once per kind with a count.

**Done when.** A project made for the test (with content of the project's own making) round
trips: its scene draws within tolerance of a reference image, its prefabs keep parents and
overrides, a controller drives the same states. The skill `sproutyard-port-unity-unreal`
and PORTING.md say what is and is not read.

## AST-4 Unreal content through its own exporter

- Status (AST-4): open; waits for the owner to choose this route
- Tier: Opus. Size: M. Wave: 2.
- Needs: an owner session (the other engine must be installed on a person's machine).
- Decisions: 0546, 0547.
- Touches: `crates/engine-import/src/unreal.rs`, a helper script shipped as a text file.

**Today.** Plain FBX, glTF, images and exported material text are read. The engine's binary
package files are recognised and reported, never read. Writing a reader for them is not
planned: the format is large, changes between versions and is not documented for this use.

**Build.** A helper the person runs in that editor's command-line mode: it exports meshes,
skeletal meshes and animations to FBX or glTF, textures to image files, materials to a JSON
description (parameters and texture slots) and levels to a JSON list of placed actors.
`library_import` reads that folder and builds library assets and prefabs, with the licence
declaration rules unchanged.

**Done when.** The helper and importer pass tests on a hand-made export folder; a real run
is an owner session and its result is recorded as counts only.

## AST-5 glTF files as scenes

- Status (AST-5): done 2026-12-10, PR 345, level usable
- Proof (AST-5): `cargo test -p engine-assets --lib piece`; `-p engine-agent --test gltf_scene` (copy synced after the file changed, owned light kept, keys kept); `-p engine-cli --test gltf_level` (walk-through `examples/gltf-level.test.json` passes twice, pinned hash; a piece draws alone); stability `gltf-level` long run 216,000 ticks, p99 0.17 ms. Linux cloud, software GPU.
- Unchecked (AST-5): files exported by real modelling tools (light units); light directions do not follow a turned copy; why a bare child collider (kinematic) stopped a walking character, so level colliders get fixed bodies.
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-4; PHY-4 for child colliders.
- Decisions: 0548, 0549.
- Touches: `crates/engine-assets/src/lib.rs`, a new operation in the agent crate.

**Why.** A level laid out in a modelling tool arrives as one `Model`: one entity, no
separate objects, lights or colliders. Kit files with many pieces in one file cannot be
used piece by piece.

**Build.** `Model.asset` accepts a node name after `#` to draw one piece of a file.
Operation `gltf_instantiate` turns a file's node tree into entities or a prefab: one entity
per node with `ChildOf`, lights and cameras from the standard extensions, and colliders
from a naming rule or node extras (box, convex, mesh, sensor). The rule is documented in
one table.

**Done when.** A sample level file becomes a scene that passes a walk-through scenario;
re-running after the file changed updates the prefab and keeps overrides; pieces of a kit
file draw alone.

## AST-6 More file formats

- Status (AST-6): done 2026-12-13, PR 441, level usable
- Proof (AST-6): `cargo test -p engine-assets --test formats --test hostile` (a pinned-pixel test per format, quantised triangle, Draco refused, damaged files, fuzz of JPEG/WebP/KTX2), the same with `--no-default-features` (each missing feature names itself), `cargo test -p engine-assets --lib inspect`, `dependency_licenses`; Linux cloud machine, no GPU. Decision 0550.
- Unchecked (AST-6): the renderer drawing a JPEG, WebP or KTX2 sprite (no GPU run), JPEG output on a machine without SIMD, KTX2 mip levels and supercompression, quantised morph targets and skins.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: TLS-13 for any new dependency.
- Decisions: 0550.
- Touches: `crates/engine-assets/src/lib.rs` (`load_image`), manifests.

**Today.** `load_image` decodes PNG only (plus `.hdr` and `.exr` for environments). Model
loading enables one glTF extension.

**Build.** JPEG and WebP for sprites, UI and scene-named textures, detected by content;
KTX2 containers with GPU block formats; mesh quantisation in glTF. Compressed-mesh
extensions only if a safe-Rust decoder exists; otherwise list them as not supported with a
clear error. Every format is a cargo feature.

**Done when.** A pinned-pixel test per format; a lean build without the features passes CI;
errors for unsupported files name the format and the feature.

## AST-7 Asset list, checks and import settings

- Status (AST-7): done 2026-12-16, PR PRNUM, level usable
- Proof (AST-7): PR 307 then streaming; `cargo test -p engine-agent --test asset_list` (a fixture per code, answers under 2 KB, sidecar changes image size/colour space and model scale/up axis), `cargo test -p engine-assets --lib import_settings inspect`, `output_budget` and `mcp_client` with all features; `-p engine-audio --lib stream`, `--lib sidecar` (marked file streams on the device player, decodes whole offline, same length, heard; broken sidecar named); drift hash unchanged; Linux cloud machine, no GPU.
- Unchecked (AST-7): `filter` and `compression` in the renderer (no GPU run); streaming through a real audio device; a sidecar edit does not trigger hot reload alone.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0551, 0509.
- Touches: a new file in the agent crate; loaders read the settings file.

**Why.** An agent cannot ask "what art does this project have, and what is wrong with it"
without opening files. Projects ship unused files and oversized textures.

**Build.** `asset_list` (kind, size on disk, pixel size or triangle count, who uses it;
paged), `asset_info` (one asset in depth), `asset_check` (missing files, unused files,
textures larger than a limit, sizes that cannot be block-compressed, meshes without
normals, sounds that clip, missing provenance or licence). A sidecar
`<file>.import.json` sets per-asset options the loaders honour: colour space, maximum size,
filtering, compression, model scale and up axis, sound streaming.

**Done when.** Fixtures trigger each check with a stable code; outputs stay under 2 KB by
default; the six proof games report no errors; `project_validate` runs the cheap checks;
skill `sproutyard-find-assets` names the operations.

## AST-8 Loading without freezing

- Status (AST-8): done 2026-12-10, PR 310, level usable, OWN-4 pending
- Proof (AST-8): `cargo test -p engine-core --test scene_change` (held change: same hashes for 1 and 100 loading frames, missing file too); `-p engine-render --test scene_loading` with lavapipe (512 MiB of textures, longest frame 55 ms against a 250 ms limit in a debug build; ten changes: same bytes, assets and GPU objects each return, no RSS growth; byte cap). 4-core Linux cloud machine.
- Unchecked (AST-8): a real window (OWN-4); a hardware GPU; the headset loop (loads in the step); scene parse and world build stay on the main thread; sprite, UI and environment images load in the frame that first draws them; one model uploads whole in one frame (0.88 s on Windows WARP, debug).
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-5, FRM-2.
- Decisions: 0552, 0553.
- Touches: `crates/engine-core/src/sim.rs` (scene change), the window loop, asset caches.

**Today.** Work outside the roadmap already takes one-off work off the frame in windowed
runs: `Jobs::later` (decision 0716), background file writes (0708, 0712) and fonts made
ready with a scene's first frame (0713). Build on these; do not add a second worker pool.

**Build.** When a scene change needs assets that are not loaded, the host shows a loading
card (an image, a bar, tips: plain data in a resource) and prepares the next scene on worker
threads, with GPU uploads under a per-frame cap. The simulation does not tick while
loading, so the change still happens "after the tick that asked", on every machine. Asset
caches get memory caps and drop what the new scene does not use. `observe_stats` reports
asset memory.

**Done when.** A scene with 500 MB of assets changes without a frame longer than a stated
limit on the software renderer; the same input gives the same hash whether loading took one
frame or a hundred (supplied-clock test); memory after ten changes is flat.

## AST-9 Generation that needs no hand measuring

- Status (AST-9): done 2026-12-16, PR 484, level usable
- Proof (AST-9): PR 240 then the rig step; `cargo test -p engine-generate` (sprite box, grounded and turned model, environment seam, texture-set maps, style line; Tripo rig: check, rig, refusal, from recorded answers); `-p engine-cli --test placed_assets` (ops file rebuilds scene byte for byte, every asset on the ground, reference placed-assets.png on lavapipe); stability `placed-assets` fast and long. Linux cloud container.
- Unchecked (AST-9): live Qwen and Tripo runs, Tripo's rig included (need the owner's keys); a hardware GPU render of the reference; facing must be given per recipe (not measured).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none; rigging depends on what the chosen provider offers.
- Decisions: 0554, 0555.
- Touches: `crates/engine-generate/src/` (`texture.rs`, `model.rs`, `recipe.rs`).

**Today.** Every generated sprite needs a hand-measured `SpriteRegion` and every model a
hand-measured `ModelPlacement` (gap G6).

**Build.** `generate_run` reports each sprite's opaque bounds and each model's size, ground
contact and facing, and can write the matching `SpriteRegion` or `ModelPlacement`. New
recipe kinds: an environment image for `Environment`; a texture set (base colour, normal,
roughness) that tiles; a collider for a model (reduced-detail meshes are already made when a model loads,
`LevelOfDetail`, so the recipe makes none). A recipe step for
a rigged model when the provider supports it, feeding ANI-5. A per-project style line that
every recipe inherits.

**Done when.** With the mock provider, a recipe yields a sprite and a model that sit
correctly on the ground in a reference image with no hand-written numbers; runs against a
live provider need a machine that holds the owner's keys (say so in your `Unchecked`
line). Closes the rest of gap G6 (PROOF-SCENES.md).

## AST-10 Fonts, input glyphs and icons in the pool

- Status (AST-10): done 2026-12-09, PR 297, level usable
- Proof (AST-10): `cargo test -p engine-pool --test pool fonts_icons_and_prompts_are_found_by_kind`; assets PR 3 adds 12 Kenney fonts, 17 prompt families, 2 icon sets through `pool_add`, then `pool_verify` (238 assets, no problems) and `asset_search` by kind `font`/`prompt`/`icon` (12/17/2). Linux x64 cloud VM.
- Unchecked (AST-10): no serif CC0 face; prompts are drawn by `{bind:...}` through a `*.prompts.json` set (decision 0757), but the pool's packs have no set file yet; packs were downloaded on the owner's PC because the library refuses cloud machines.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: access to the assets repository.
- Decisions: 0556.
- Touches: the assets repository (through `pool_add` and `pool_ingest`), pool index.

**Build.** Add fonts whose licence allows embedding (sans, serif, mono, pixel, display),
key and gamepad prompt images, and a UI icon set, each with source and licence, tagged for
`asset_search`. UI-1 takes its built-in fonts from here and INP-1 its prompts.

**Done when.** `asset_search` finds each by kind; `pool_verify` passes; licences are in the
pool records.

## AST-11 Bring the porting tables up to date

- Status (AST-11): done 2026-12-02, PR 131, level usable
- Proof (AST-11): `cargo test -p engine-port` and `cargo test -p engine-cli --features port --test port_e2e`; `cargo test -p engine-port --test table_names` is the new name check, run on a Linux cloud machine. Gaps went from 98 (Unity 54, Unreal 44) to 41 (Unity 31, Unreal 10); rewrites were checked too. Remaining gaps by package (a gap naming two counts for both): CORE-3 6, TLS-2 6, ANI-2 4, INP-2 3, CORE-1 2, CORE-2 2, CORE-5 2, CORE-7 2, FRM-4 2, AST-8 1, AUD-3 1, CORE-8 1, FRM-6 1, PHY-5 1, WLD-3 1, Not planned 6.
- Unchecked (AST-11): no real Unity or Unreal project was ported with the new tables; saving from a script is still a `rewrite` (scripts cannot trigger a save).
- Tier: Sonnet. Size: M. Wave: 0.
- Needs: none.
- Decisions: 0557.
- Touches: `crates/engine-port/data/unity.json`, `crates/engine-port/data/unreal.json`,
  the generated porting map in `docs/ai/reference/`.

**Why.** The tables say what an outside API becomes here. About a hundred entries are
marked `gap`, and many of those features have since landed: skeletal animation, particles,
joints, collision layers, point and spot lights, scene change, save data, forces from
scripts, world text, ray casts in scripts, cursor lock. An agent porting a game is told to
work around things that exist.

**Build.** Go through every `gap` and `rewrite` entry in both files against the reference
docs (`docs/ai/reference/components.md`, `operations.md`, `sproutyard.d.ts`). Fix the status,
the target and the note. Where a real gap remains, name the roadmap package that closes it
(for example `Time.timeScale`: CORE-1). Regenerate the porting map.

**Done when.** No entry says a feature is missing when the reference docs list it (a test
checks that every component or call named in a `sproutyard` field exists); the porting
tests in `crates/engine-cli/tests/port_e2e.rs` pass; a count of remaining gaps per
package is in the pull request.

## AST-12 Packed, prepared game data

- Status (AST-12): done 2026-12-14, PR 457, level slice
- Proof (AST-12): `cargo test -p engine-cli --features package --test packed_game` (every starter-adventure scene: same state hash packed and loose; one changed texture changes one blob; a flipped byte gives `pack.corrupt`, no panic), `engine-host` pack and files units (every flipped byte caught), `prepared_results_equal_what_the_loader_makes`; `cold_start_numbers` in release on lavapipe, 4-core cloud VM: three 2048x2048 textures 5.28 s loose, 2.69 s packed (2.0x), same picture; showcase 1.82 s both.
- Unchecked (AST-12): a full `package_build` and smoke run (needs zigbuild), Windows, a hardware GPU, store patch sizes; images outside models are not prepared.
- Tier: Opus. Size: L. Wave: 2.
- Needs: AST-6, AST-7, AST-15 (step 1 below, taken out by decision 0333: build the pack
  and memory roots on it). Unlocks: PLT-2, PLT-3, faster starts, smaller patches.
- Decisions: 0558, 0559, 0560.
- Touches: `crates/engine-package/src/`, `crates/engine-host/src/file.rs`, every loader's
  file access.

**Today.** A packaged game is a zip of the game folder: scenes as JSON, PNG, GLB, script
source. At start the game decodes, builds mip levels and compresses textures itself.

**Build.**
1. One file-access layer in the host crate that every loader uses: loose files in
   development, pack files when shipped, memory where there is no disk.
2. A pack format of the project's own: a header, a sorted table, content-hashed blobs,
   optional compression; stable ordering so store patches stay small; an integrity check.
3. A build step that prepares assets per target: textures compressed with mip levels,
   meshes in the renderer's layout with their reduced-detail versions, scripts stripped to
   JavaScript, scenes validated. `package_build` uses it; a `--loose` option keeps today's
   layout.

**Done when.** A packed game gives the same `state_hash` and screenshots as the loose one;
cold start of the showcase scene is at least twice as fast, with numbers; changing one
texture changes one blob; a corrupted pack is detected and reported, not crashed on.

**Open question (AST-12).** The showcase scene's first start does no asset work worth
preparing (one 3 KB model): 1.8 s of it is the GPU driver compiling render pipelines, the
same packed or loose. A scene with three 2048x2048 textures starts twice as fast packed,
which is what this line was for. Choices for the plan refresh: read the line as "a textured
scene", as done; or a rendering package for pipeline start-up (a pipeline cache saved on the
player's first run, or fewer pipelines built before the first frame).

## AST-13 A fuller pool and live sources

- Status (AST-13): done 2026-12-16, PR 487, level usable, OWN-2 pending
- Proof (AST-13): Poly Haven and ambientCG search and ingest replayed from a capture of the real sites (283 answers, `SPROUTYARD_POOL_REPLAY`); `pool_coverage` on the assets repository (PR 5): 282 assets, all 8 categories at target (skies 6, music 6, sounds 26, props 31, textures 30); `cargo test -p engine-pool` (coverage rules, replay, HDRI sky). Capture on a desktop PC, the rest on a Linux cloud machine.
- Unchecked (AST-13): Kenney and Quaternius downloads by URL (browser-only links, other host) and KayKit by URL; nobody has listened to the made music and sounds.
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: a machine that can reach the CC0 sources.
- Decisions: 0561.
- Touches: `crates/engine-pool/src/sources/`, the assets repository.

**Build.** Run the online adapters against the real sites once and fix what differs from
the scripted answers (UNVERIFIED.md); a coverage report per category (rigged characters,
environment kits, props, textures, sky images, sounds, music, fonts) with targets; fill the
thinnest categories.

**Done when.** The UNVERIFIED lines about live adapters are removed or narrowed; the
coverage report is a pool operation; each category meets its target.

## AST-14 Porting gaps close with their package

- Status (AST-14): done 2026-12-02, PR 166, level usable
- Proof (AST-14): `cargo test -p engine-port`: `every_gap_names_a_package_or_says_not_planned` now fails on a gap whose packages are all done (unit test plants one); today's 3 rows turned over (`OnDisable`, `gameObject.SetActive`, `AudioSource.PlayClipAtPoint`) plus the `OnEnable` row, the two save rows corrected, porting map regenerated. Gaps left: 32 by package: TLS-2 6, ANI-2 4, INP-2 3, CORE-1 2, CORE-5 2, CORE-7 2, FRM-4 2, AST-8 1, CORE-8 1, FRM-6 1, PHY-5 1, WLD-3 1, Not planned 6. Linux cloud machine.
- Unchecked (AST-14): the Unreal table has no row for these calls, so none turned over there.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0562.
- Touches: `crates/engine-port/tests/table_names.rs`, the two tables under
  `crates/engine-port/data/`, the regenerated porting map, the skill
  `engine-finish-change`.

**Why.** AST-11 made every remaining gap in the porting tables name the package that closes
it, and nothing turns a row over when that package lands: CORE-2 is done and the rows for
`SetActive` and `OnDisable` still say gap. Two rows (`PlayerPrefs`, `SaveGameToSlot`) also
say a script cannot ask for a save, while `engine.emit("save_request", ...)` has done that
since the save module landed (`crates/engine-save/src/autosave.rs`). Found by the first
plan refresh (decision 0331).

**Build.**
1. Extend `every_gap_names_a_package_or_says_not_planned`: a gap whose named packages are
   all `done` on the status board fails, naming the row and the packages. From then on the
   pull request that marks a package done turns its rows over as well, because its own
   check fails otherwise.
2. Turn over the rows this finds today, each to names that exist in the reference docs, and
   correct the two save rows. The row for loading a slot stays: a script cannot ask for a
   load.
3. Regenerate the porting map.
4. The test now reads two areas' files (the tables and the roadmap pages), so add it to
   "Right before merging" in the skill `engine-finish-change`.

**Done when.** The test fails on a planted gap that names a done package and passes on the
corrected tables; `port_map` shows the corrected rows; your proof line gives the count of
gaps by package as AST-11's does.

## AST-15 One way to read a game's files

- Status (AST-15): done 2026-12-07, PR 266, level slice
- Proof (AST-15): `loaders_use_the_file_layer` (engine-host), `file_layer` (engine-agent), `named_files_are_read_through_the_layer` (engine-assets); drift hash, proof_scenes, engine-render references (lavapipe) unchanged; perf_suite sim/ x3 against main: 14 state hashes equal, load total 160.1 vs 158.7 ms (debug, 4-core cloud VM).
- Unchecked (AST-15): hot reload of a changed file inside a laid folder; Windows path case; no user-facing way to lay folders yet (SHP-7).
- Tier: Opus. Size: M. Wave: 2.
- Needs: none. Unlocks: SHP-7, AST-12, WLD-11's cell files off the main thread.
- Decisions: 0563.
- Touches: `crates/engine-host/src/file.rs`, every loader's file access.

**Why.** This is step 1 of AST-12, taken out so that mods and streamed worlds do not wait
for the pack format. Loaders open files each in their own way today.

**Build.** One file-access layer in the host crate that every loader uses: an ordered list
of roots (the game folder, then others laid over it), a lookup that says which root a
file came from, reads that can be asked for off the main thread, and a bound on open
files. Pack files and memory roots are AST-12's.

**Done when.** No loader opens a game file except through the layer (a test greps for
it); a second root laid over the first replaces one texture and adds one scene in a test;
state hashes, screenshots and start time of the proof games are unchanged.

## AST-16 Asset bench: measure, view, compare and review a model

- Status (AST-16): done 2026-12-11, PR 389, level usable
- Proof (AST-16): `cargo test -p engine-agent --test asset_bench` (a fixture per fault named by `asset_stats`; pinned `asset_view` sheet, a 10x model and a flipped face differ from it; `asset_compare` lists exactly each planted change; scripted Y key in the viewer read by `asset_list`; no operation writes `approved`; answers under 2 KB), `output_budget`, `skills`; Linux cloud machine, lavapipe.
- Unchecked (AST-16): `sproutyard view` window, key and mouse input (OWN-1 of 2026-12-11: opened, drew the lit model, closed after 400 frames on a real screen); wireframe on a GPU without line drawing.
- Tier: Opus. Size: L. Wave: 2.
- Needs: AST-7; AST-1 for hot reload in the window.
- Decisions: 0564, 0628.
- Touches: `crates/engine-agent/src/asset_list.rs` (new files beside it),
  `crates/engine-cli/src/render.rs`, `crates/engine-cli/src/main.rs` (a `view` command).

**Why.** An agent that makes or imports a model cannot look at it without building a scene
round it, cannot say how it differs from the version before, and has nowhere to keep a
person's verdict. `asset_info` and `asset_check` (AST-7) give sizes and faults, not a look,
and AST-9 measures generated models only.

**Build.**
1. `asset_stats`: triangles and vertices per part and per detail level, materials and their
   texture sizes, bounds in metres, whether vertex colours are present (read since decision
   0385), bones and clips, draws as the renderer would group them, and a memory estimate.
   Under 2 KB.
2. `asset_view`: headless pictures of one model with nothing else to set up. Named shots
   (front, side, top, three-quarter), a turntable strip and one sheet of them all; modes for
   lit, unlit, wireframe over lit, normals, vertex colours, a UV checker and each detail
   level; a fixed studio light and a ground grid with a 1 m mark, so size is read off the
   picture.
3. `asset_compare`: two models, or two versions of one. Their statistics side by side, a
   difference image per shot, and what changed (bounds, triangle count, materials) under
   stable codes.
4. Verdicts: a small file beside the asset holding approved, rejected or needs work for a
   version hash, a note, and whether a person or an agent gave it (never a name). Approval
   is written only from the window, by a person's action; operations read verdicts and write
   the other two. `asset_list` gains a filter by verdict.
5. `sproutyard view <file>`: a window with an orbit camera over the same code, the modes on
   keys, hot reload when the file changes (AST-1), approve and reject on keys.
6. `asset_view_control`: an agent sets the model, the shot and the mode of an open window
   and reads back what it shows, so a person and an agent look at the same thing.

**Done when.** A fixture model for each planted fault (a flipped normal, a missing texture,
a detail level heavier than the one before it, a size ten times too large) is named by
`asset_stats` or shows in a pinned `asset_view` sheet; `asset_compare` of two fixtures lists
exactly the planted differences; a verdict given in the window by a scripted key is read by
`asset_list`, and a test shows no operation can write "approved"; outputs stay under 2 KB;
the editor gets no new panel; a skill page, and `sproutyard-find-assets` names the
operations.

**Not in this package.** Editing a model. Animation beyond a pose sheet of a named clip. A
browser for a whole library.
