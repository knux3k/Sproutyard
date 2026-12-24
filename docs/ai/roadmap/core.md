# Roadmap: core building blocks (CORE)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0340 to 0359 (spare: 0359; 0358 is lent to
PHY-17).

## Area rules

- Every new type is opt-in: a scene without it computes exactly what it computes today. The
  drift hash in `CLAUDE.md` and every pinned `state_hash` stay the same.
- New state that a tick reads is a registered component or resource, so it is saved, restored,
  hashed and sent to late joiners without extra code. Never keep tick state in a static or in
  a runner.
- A change to `Sim` reaches every runner. Check each: `crates/engine-cli/src/lib.rs`
  (headless `run`), `crates/engine-render/src/window.rs` (window loop),
  `crates/engine-cli/src/xr.rs`, `crates/engine-agent/src/session.rs` (live sessions),
  `crates/engine-net/src/sim.rs` (lockstep) and `crates/engine-agent/src/stability.rs`.
- Math on the tick uses `+ - * /` and `libm` only (ARCHITECTURE.md, determinism).
- Stage order is fixed in `crates/engine-core/src/module.rs` (`Stage`): Input, Script,
  Logic, Physics, Effects, End. Say which stage a new system runs in.

## CORE-1 Time control: pause, slow motion, fast forward

- Status (CORE-1): done 2026-12-02, PR 156, level usable, OWN-4 pending
- Proof (CORE-1): `cargo test -p engine-cli --test time_control` (100 paused ticks, timers, equal to an unpaused run, save while paused, `net_simulate`); `time::tests` (scale 0.5 runs half the ticks); stability mode `time-control`; fmt, clippy, full `cargo test`, drift hash unchanged; Linux cloud container, no GPU.
- Unchecked (CORE-1): scale in a real window and headset (OWN-4); animation and particles on `WhilePaused` entities, world UI panels and XR hand tracking stay frozen while paused (0340); sounds wait for AUD-2's pause part.
- Tier: Opus. Size: M. Wave: 1.
- Needs: nothing for the engine part; the script example needs SCR-1 (`engine.setResource`).
  Unlocks: UI-6, SHP-1, A11Y-3, TLS-6.
- Decisions: 0340, 0341.
- Touches: `crates/engine-core/src/builtin.rs`, `crates/engine-core/src/sim.rs`, the
  script timers in `crates/engine-script/src/lib.rs`, the runners named in the area rules.
  Collides with: FRM-1 (both edit `advance` in the window loop), SCR-1 and SCR-2 (script
  crate).

**Why.** Every game needs a pause. Slow motion and fast forward are common, and a game speed
option is an accessibility feature. The porting table lists `Time.timeScale` as a gap.

**Today.** Time is `FixedStep { dt }` and `SimClock { tick }` only. Script timers
(`engine.after`, `engine.every`) and `DestroyAt` count `SimClock` ticks. The window loop turns
real time into ticks in `advance`. Nothing can stop the game while a menu stays alive.

**Build.**
1. Resource `TimeControl { paused: bool, scale: f32, paused_ticks: u64 }` in core.
   `paused_ticks` is written by the engine. Game time is `tick - paused_ticks`.
2. `scale` never changes `dt`. It is how many ticks run per real second: the window loop, the
   XR loop and the lockstep host multiply elapsed real time by it (clamp 0.05 to 8; the
   existing catch-up cap stays). A headless run with `--ticks N` runs N ticks whatever the
   scale, so tests do not change. Slow motion is smooth once FRM-1 lands.
3. While `paused`: `Stage::Input` runs; `Stage::Logic`, `Stage::Physics` and `Stage::Effects`
   do not; in `Stage::Script` only entities with the new marker `WhilePaused` run. The engine
   adds 1 to `paused_ticks` per paused tick.
4. Clocks per script: `engine.tick` and timers use game time, except on a `WhilePaused`
   entity, where they use `SimClock`. `DestroyAt` uses game time. Record the rule for an
   entity that gains or loses the marker with timers pending.
5. Editor and session "pause" (the host stops stepping) is a different thing and stays.

**Done when.**
- A test scene (falling body, a script that pauses on an action, a `WhilePaused` menu script):
  the body's `Transform` is the same before and after 100 paused ticks; a 1 s timer set
  0.5 s before the pause fires 0.5 s of game time after it ends; the menu script's own timers
  keep running.
- After the same number of game ticks, a paused-and-resumed run and an unpaused run agree on
  every gameplay component (compare `observe_query` output, not `state_hash`).
- Save while paused, load, and the game is still paused. `net_simulate` with a pause action
  keeps all peers equal.
- The window loop test: scale 0.5 over 2 s of supplied time runs half the ticks.
- A stability mode `time-control`; drift hash unchanged; `TimeControl` and `WhilePaused` in
  the reference docs; the skill `sproutyard-write-script` says how to pause.

**Not in this package.** Animation and particles on `WhilePaused` entities stay frozen (say
so in your `Unchecked` line). Sound: AUD-2 has landed, and its `pause_with_game` buses wait
for `TimeControl.paused`. Joining the two is AUD-2's pending part, taken after this package
(ROADMAP.md, "Take a package", step 10).

## CORE-2 Inactive entities

- Status (CORE-2): done 2026-12-02, PR 133, level usable
- Proof (CORE-2): tests `inactive` in core, physics, script, audio, anim, nav, render, cli; `an_off_panel_is_not_drawn_and_takes_no_clicks` (ui3d), `an_off_block_is_not_grabbed` (xr); stability mode `inactive-toggle` (fast length); fmt, clippy, full `cargo test`, drift hash unchanged; Linux cloud container, no GPU.
- Unchecked (CORE-2): pixels in a real window and on a GPU (drawing checked through extract only); voices stopping on a sound device; the long `inactive-toggle` length; porting table rows for `SetActive` and `OnDisable` still say gap (AST-11 edits that table).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: UI-6, AI-5, CORE-4 (pooled spawns).
- Decisions: 0342, 0343.
- Touches: core (`crates/engine-core/src/hierarchy.rs`, `crates/engine-core/src/spatial.rs`),
  one query filter in each module crate (physics, audio, script, anim, nav, ui3d, xr, render
  extract). Collides with: any package editing those crates' system queries; land it early.

**Why.** Turning an object off without deleting it is how menus, pooled bullets, doors and
optional level parts are built. The porting table lists `SetActive` and `OnDisable` as gaps.

**Today.** `Hidden` (`crates/engine-core/src/spatial.rs`, decision 0320) only stops drawing:
the entity's script still runs, its collider still collides, its sound still plays.

**Build.**
1. Marker component `Inactive` (authored, saved, hashed). An entity is off when it or any
   ancestor through `ChildOf` has it.
2. The engine keeps a derived marker (suggested name `Off`) on every off entity, updated in
   hierarchy order at the start of the tick and after scripts. `Off` is not a scene type: it
   is never saved or hashed, and it is rebuilt on load and restore.
3. Every module leaves `Off` entities out: no drawing, no light, no physics body or collider
   (removed from the physics world and put back with its last velocity cleared), no script
   turn, no sound, no nav agent or obstacle, no UI drawing or clicks.
4. Scripts: hooks `onEnable(self)` and `onDisable(self)`; `entity.active` (true when not off)
   and `entity.setActive(bool)`. Timers of an off entity keep their remaining time.
5. `observe_tree` and `observe_query` show an `inactive` flag; operations edit `Inactive`
   like any component.

**Done when.**
- One test per module proves an off entity does nothing there and comes back correctly.
- A parent turned off turns its children off; turning it on restores exactly the children
  that were not `Inactive` themselves.
- Save and restore keep the off set; a snapshot taken with entities off restores to the same
  `state_hash`.
- `Off` never appears in a scene file, a save or the reference docs.
- Stability mode `inactive-toggle` (entities switched on and off every few ticks for the long
  length, no growth in memory or body count).

**Not in this package.** Pool helpers for scripts (AI-5 kit). Per-component enable flags.

## CORE-3 Tags, children and recursive delete

- Status (CORE-3): done 2026-12-02, PR 147, level usable
- Proof (CORE-3): `cargo test -p engine-script --test tags` (tagged, hasTag, parent, children; destroyed parent's parts get `onDestroy` in id order the same tick; same hash twice); `cargo test -p engine-agent --test hierarchy` (`entity_delete` with and without `keep_children`, file and session, `observe_query` `tag`, `observe_tree` `nest`, empty tag refused by `scene_validate`); full suite, drift hash unchanged; Linux cloud container.
- Unchecked (CORE-3): Windows run (CI after merge); `tsc` check of the new typings.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: SCR-1 merged (same script files). Unlocks: AI-5, AST-3.
- Decisions: 0344.
- Touches: core (new file for `Tags`), `crates/engine-script/src/prelude.js`,
  `crates/engine-script/src/typings.rs`, `crates/engine-agent/src/observe.rs`,
  `crates/engine-agent/src/edit.rs`.

**Why.** "All enemies", "everything under this door" and "delete this with its parts" are
asked in every game. The porting table lists tags, `GetChild` and `childCount` as gaps.

**Today.** `engine.find(name)` returns one entity and `engine.query(component)` all with a
component. Nothing lists children. When a parent is destroyed its children stay where they
were (`Order::rebuild` in `crates/engine-core/src/hierarchy.rs` leaves them out of placing).

**Build.**
1. Component `Tags { tags: [String] }`, kept sorted and without repeats by validation.
2. Scripts: `engine.tagged(tag)` (ascending id), `entity.hasTag(tag)`, `entity.parent`,
   `entity.children` (ascending id). `engine.destroy` and the `entity_delete` operation take
   the entity's descendants with it; `entity_delete` gets `keep_children: true` for the old
   behaviour and reports the ids it removed.
3. `observe_query` gets a `tag` filter; `observe_tree` can nest children under parents.

**Done when.** Tests cover each call; a destroyed parent's children get `onDestroy` in id
order in the same tick; typings and the reference docs are regenerated; the script skill
names the new calls; `scene_validate` refuses a `Tags` list with an empty string.

## CORE-4 Prefabs

- Status (CORE-4): done 2026-12-02, PR 134, level usable
- Proof (CORE-4): `cargo test -p engine-agent --test prefabs` (100 copies synced, owned kept, apply, nesting, cycle, hash equal without markers); `script_e2e` prefab test (pinned hash twice); `save_ops` with `examples/prefab-spawner.scene.json`; stability `prefab-spawning` 216,000 ticks passed, heap +0.9 MiB once the event log reached its cap; full suite, drift hash unchanged; Linux cloud container.
- Unchecked (CORE-4): Windows run (CI after merge); `tsc` check of `spawnPrefab` typing; long mode in release timing.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none (script call after SCR-1). Unlocks: CORE-5, AI-5, AI-6, AST-3, WLD-4.
- Decisions: 0345, 0346, 0347.
- Touches: `crates/engine-agent/src/prefab.rs`, `crates/engine-agent/src/edit.rs`, core
  (new file), script host (`spawnPrefab`), `crates/engine-package/src/files.rs`.

**Why.** A game is built from repeated things: enemies, pickups, trees, UI rows. Without a
shared template, changing one means editing every copy, and an agent pays tokens for each.

**Today.** `prefab_instantiate` places an imported library prefab (from a Unity file) as plain
entities with no link back. Scripts have `engine.spawn(components)` and `engine.clone(source)`.

**Build.**
1. Scenes stay flat. A prefab is a file plus link markers; nothing is expanded at load. This
   keeps capture, saves, snapshots and reload as they are.
2. File `*.prefab.json`: `format: "marionette.prefab"`, `version: 1`, `entities` in the scene
   entity shape with ids local to the file; the first entity is the root. Validated against
   the registry like a scene; references inside it use local ids.
3. Component `PrefabLink { prefab, key, root, overrides }` on every placed entity: the file,
   the local id, the root's scene id and the names of the components this copy owns. The
   root's `Transform` and name always belong to the copy. Override tracking is per component.
4. A shared helper that copies entities into a scene or world with fresh ids and remaps every
   `SceneRef` field (found through reflection). CORE-5 reuses it.
5. Operations: `prefab_create` (entities of a scene become a file and a linked copy),
   `prefab_instantiate` gains `file` for project prefabs, `prefab_status` (stale or changed
   copies, per scene, paged), `prefab_sync` (rewrite the components a copy does not own),
   `prefab_apply` (write a copy's changes back to the file). Edit operations on a linked
   entity add the component to `overrides`.
6. Play time: resource `PrefabSet { files }` lists what a scene may spawn; files load at
   module init. `engine.spawnPrefab(file, {at, overrides, state}, name)` and a Rust function
   spawn copies with ids from `SpawnIds`. A file not in the set is refused with a fix.
7. `observe_tree` shows a prefab copy as one line unless asked to expand it (token use).
8. Nesting is allowed; a cycle is refused. Packaging ships the files in `PrefabSet`.

**Done when.**
- Round trip: create, place 100 copies, change the file, `prefab_sync`; all copies follow,
  owned components are untouched, and the scene still validates.
- A scene with copies gives the same `state_hash` as the same scene without link markers
  apart from the markers themselves; say so in the decision.
- Spawning by script is deterministic across two runs and survives save and load.
- `project_validate` reports stale copies and missing files with codes; a stability mode
  spawns and destroys prefab copies for the long length.
- A skill update (`sproutyard-build-scene`).

**Not in this package.** Converting imported Unity prefabs to this format (AST-3). Variants.

## CORE-5 Scene composition: carried state and added scenes

- Status (CORE-5): done 2026-12-06, PR 234, level usable
- Proof (CORE-5): core `tests/scene_change.rs`; `engine-physics --test scene_add` (bodies at once, flat over 25 rounds); `engine-render --test scene_add` (window pacer draws adds, drops removals); cli `scene_compose` (levels scenario twice, save mid level 2, script add and remove); stability `levels` and `scene-add-cycle` fast in release (memory +0.18 MiB); drift hash unchanged; Linux cloud container, no GPU.
- Unchecked (CORE-5): a real window and GPU; Windows; long stability lengths; headset and lockstep runs (same `Sim::step`); `tsc` on the new typings.
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-4 (id remap helper), SCR-1. Unlocks: AST-8, UI-6.
- Decisions: 0348, 0349.
- Touches: `crates/engine-core/src/sim.rs`, `crates/engine-core/src/module.rs`,
  `crates/engine-core/tests/scene_change.rs`, script host.

**Why.** A game is more than one scene: levels share a HUD, a score lives across levels, big
worlds load in pieces. The porting table lists `DontDestroyOnLoad` as a gap.

**Today.** `SceneChange { path }` replaces the whole scene after the tick and keeps the tick
count, RNG and event log (decision 0176). Nothing else survives and nothing can be added.

**Build.**
1. Resource `GameState { data }`: JSON text that survives `SceneChange`, is hashed and saved.
   Scripts: `engine.game.get(key)` and `engine.game.set(key, value)`.
2. Added scenes: a request resource (suggested `SceneAdd { path, tag }`, honoured after the
   tick like `SceneChange`) loads another file's entities with fresh ids, remapped references
   and a marker `FromScene { tag }`; `SceneRemove { tag }` deletes them. Resources in an added
   file are ignored and reported once in the event log.
3. Module init after an add must not rebuild what already runs: use the same per-entity path
   as script spawns.

**Done when.** A two-level example with a shared HUD scene passes a scenario test that plays
both levels; `GameState` survives a change and a save; adding and removing a 1,000-entity
scene 100 times leaves the entity count, body count and memory flat (stability mode);
both requests work headless and in a window.

**Not in this package.** Entities that survive a change (needs an id rule; write the design
as an open question first). Loading in the background (AST-8). Streaming by distance.

## CORE-6 Live session edits that cost the change

- Status (CORE-6): done 2026-12-06, PR 204, level usable
- Proof (CORE-6): agent `tests/live_edits.rs`: 1,000 random edit sequences from every registered type's schema, in place vs reload, equal hash after each edit, refused edits leave the hash (cloud container, debug). `engine_budgets` (release, cloud container): one `component_set` on a 10,000 entity session 1.7 ms, reload 103 ms (1.6%). Drift hash unchanged.
- Unchecked (CORE-6): Windows; the reference desktop; a game module that builds state in `init` without listing its types (decision 0351).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: the editor application's edit speed, TLS-6.
- Decisions: 0350, 0351.
- Touches: `crates/engine-agent/src/edit.rs`, `crates/engine-agent/src/session.rs`,
  `crates/engine-core/src/scene_index.rs`, `crates/engine-core/src/sim.rs`.
  Collides with: the editor workstream (decisions 0130 to 0139): tell it before starting.

**Why.** An agent or a person tuning a running game edits one value at a time. FOCUSES.md
lists this as an open performance gap.

**Today.** Edits to scene files are indexed (decision 0270). An edit to a live session calls
`reload_scene` with the whole edited scene (`crates/engine-agent/src/edit.rs`), so every
edit costs the whole scene and rebuilds each module's runtime state.

**Build.**
1. Apply the `Changed` set of an edit to the world directly: insert, replace or remove the
   named components, create or delete the named entities, then run the per-entity paths that
   script spawns already use.
2. Keep a list of resources whose change still needs a reload (for example
   `PhysicsSettings`) and fall back for those only.
3. Validation runs on the changed entities and their references, not the whole scene.

**Done when.**
- Property test: for every registered component and 1,000 random edit sequences, the world
  after direct edits has the same `state_hash` as a world reloaded from the edited scene.
- Budget test in `engine_budgets`: one `component_set` on a live 10,000-entity session costs
  under 5% of a reload and under 5 ms in a release build (say where it was measured).
- A refused edit leaves the session exactly as it was (hash before equals hash after).

## CORE-7 Curves and tweens

- Status (CORE-7): done 2026-12-06, PR 233, level usable
- Proof (CORE-7): `cargo test -p engine-core --lib tween` (16 easings pinned at 11 points, save and restore mid-way, pause); `-p engine-script --test tween`; `tween_budgets` (10,000 tweens 1.6 ms, budget 4); stability mode `tweens`; drift hash unchanged; Linux cloud, no GPU.
- Unchecked (CORE-7): `tween_budgets` runs in CI's perf job after the merge; only `f32` fields can be eased (0352).
- Tier: Sonnet. Size: M. Wave: 2. Escalate if a field path cannot be written through
  reflection without `unsafe` or a new dependency.
- Needs: SCR-1. Unlocks: UI-7, ANI-7, AI-5.
- Decisions: 0352.
- Touches: core (new files), script prelude and typings.

**Why.** Easing a value over time (a door, a fading panel, a camera move) is written by hand
in every script today. The porting table lists `AnimationCurve` as a gap.

**Build.**
1. `Curve`: keys of time and value with step, linear or cubic segments, plus named easings
   (quad, cubic, back, bounce, elastic; in, out, in-out). Sampling is a pure function.
2. Component `Tweens { list }`: each entry names a component field path on the same entity,
   start and end values, start tick, length in ticks, easing, repeat and yoyo. A system in
   `Stage::Logic` writes the value from the start values every tick (no accumulation), emits
   `tween_done` and removes finished entries. Game time from CORE-1 when present.
3. Scripts: `engine.tween(entity, path, to, seconds, options)`, `engine.ease(name, t)`,
   `engine.curve(keys).at(t)`.

**Done when.** A table test pins every easing at 11 points; a tween is identical after save
and restore mid-way; 10,000 tweens meet a budget test; typings regenerated; skill updated.

## CORE-8 Noise helpers

- Status (CORE-8): done 2026-12-07, PR 268, level usable
- Proof (CORE-8): `cargo test -p engine-jobs-ts --test noise` (64 inputs bit-equal in Rust, script and job for all three kinds; 1,024 x 1,024 five-octave height job 0.27 s debug, same on any thread count); `noise::tests` (range, pinned bits, smoothness); typings sample; drift hash unchanged; Linux cloud container, no GPU.
- Unchecked (CORE-8): release-build timing; fbm3 is Rust only (no script or job call yet).
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: none. Unlocks: WLD-3, WLD-4.
- Decisions: 0353.
- Touches: core (new file), script host, `crates/engine-jobs-ts/src/compile.rs` (built-in
  functions), their typings.

**Why.** Terrain, clouds, shake and variation all start from noise. The porting table lists
`Mathf.PerlinNoise` as a gap, and each game copies its own today.

**Build.** Value, gradient and simplex noise in 2D and 3D plus layered noise (octaves,
lacunarity, gain), seeded, from integer hashing and `libm` only. The same function in Rust
(`engine_core`), scripts (`engine.noise2`, `engine.noise3`, `engine.fbm2`) and job
TypeScript.

**Done when.** One table of 64 inputs gives bit-equal results in Rust, a script and a job
(test); a job filling a 1,024 by 1,024 height array meets a budget; docs and typings updated.

## CORE-9 Small helpers for Rust game modules

- Status (CORE-9): done 2026-12-06, PR 205, level usable
- Proof (CORE-9): `copy::tests::spawn_scene_entity_shares_the_counter_and_never_reuses_an_id`, `sim::tests::content_hash_leaves_out_only_the_tick`, rust-module `spring` test `rust_code_spawns_a_scene_entity_that_saves_and_settles`; reference docs regenerated; drift hash unchanged; fmt, clippy; Linux cloud container, no GPU.
- Unchecked (CORE-9): the full `cargo test` (runs on main after the merge).
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0354.
- Touches: `crates/engine-script/src/lib.rs` (`SpawnIds`), core, `crates/engine-agent/src/session.rs`.

**Why.** Rust game modules (decision 0062) hit two small walls that scripts do not.

**Build.**
1. `SpawnIds` is in core already (`engine_core::copy`, decision 0345; the script crate
   re-exports it). Add `spawn_scene_entity(world, name) -> (Entity, SceneId)`, so Rust code
   and scripts share one id counter even in a build without the script feature. Scene files
   keep loading unchanged.
2. Add a `content_hash` beside `state_hash` in `session_snapshot` and `scene_run` output: the
   same hash without the tick counter, for comparing worlds reached by different routes.
   `state_hash` itself never changes meaning.

**Done when.** The `examples/rust-module` template spawns an entity through the helper in a
test; two worlds that differ only in tick count share a `content_hash`; reference docs
regenerated.

## CORE-10 Slow systems: work in slices, on a budget

- Status (CORE-10): done 2026-12-09, PR 280, level usable, OWN-4 pending
- Proof (CORE-10): `cargo test -p engine-cli --test slow_systems` (100,000 cells once per pass at speeds 0.5, 1, 8 across pauses; save and restore; a module system on the job pool same hash on 1 and 4 threads; drift hash); `slow::tests` (even slices, pinned turns under budget, 14 us a tick for 64 systems in release); stability mode `slow-systems`; Linux cloud container, no GPU.
- Unchecked (CORE-10): a window or headset at speed 8 (OWN-4); scheduler cost on other machines.
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-1. Unlocks: WLD-14, NAV-5's far bands, any game's growth or economy step.
- Decisions: 0355, 0356.
- Touches: `crates/engine-core/src/module.rs` (a new file beside it), script host,
  `crates/engine-agent/src/observe.rs`.

**Why.** Weather, growth, an economy or a far crowd need not run every tick, and run all
at once they stall the frame that gets them. Each module would otherwise write its own
"every N ticks, a part at a time".

**Build.**
1. A slow system is registered with a period in ticks and a count of work units (cells,
   towns, agents). Each tick the scheduler hands it the next slice of units, so one full
   pass takes one period. The slice is a pure function of the tick and the unit count:
   never of measured time, so every machine does the same work in the same tick.
2. Resource `SlowSystems { budget_units }` and a hashed cursor per system. When the
   slices of all systems due in a tick exceed `budget_units`, the later ones (by name)
   wait a tick; nothing is skipped.
3. Rust API for modules, and for scripts `engine.everySliced(period, count, fn)`. A slow
   system sees game time, so pause and speed (CORE-1) apply.
4. `observe_stats` lists each slow system: period, units per tick, last cost in
   microseconds, ticks it waited. Cost is reported, never used to decide.

**Cost.** The scheduler itself under 0.05 ms a tick for 64 systems.

**Done when.** A test system over 100,000 units touches every unit exactly once per
period at speeds 0.5, 1 and 8, across a save and a pause; two systems over budget
alternate in a pinned order; same hash on 1 and 4 threads; a scene with no slow system is
unchanged; stability mode.

## CORE-11 Time groups: a paused world with live hands, and faster fast forward

- Status (CORE-11): done 2026-12-10, PR 311, level usable, OWN-1 pending
- Proof (CORE-11): engine-cli tests `time_groups` (held box follows a scripted grip, live
  walker equals an unpaused one, rest bit for bit; speed 64 fast vs slow loop: same hash),
  `xr` `fast_forward_keeps_the_headset_rate` (simulated headset, CI); render `particles`
  frozen emitters; `time.rs` units. Drift hash unchanged. Cloud container, software Vulkan.
- Unchecked (CORE-11): the headset test ran only in CI's simulated headset; a real screen or
  headset at speed 64; a held body's broad phase stays stale until the world runs (queries).
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-1.
- Decisions: 0357.
- Touches: `crates/engine-core/src/time.rs`, `crates/engine-core/src/sim.rs`, the
  runners named in the area rules.

**Today.** While `TimeControl.paused` is set only `WhilePaused` scripts run: animation,
particles, world panels and tracked hands stay frozen (CORE-1's unchecked line). `scale`
stops at 8.

**Build.**
1. `WhilePaused` on an entity keeps all of it alive in a pause: its animation, physics as
   a kinematic body, particles, panels and hand tracking, each on `SimClock`. A player's
   hands and menus then work in a stopped world. Write down what a live entity may do to
   a paused one (it may hold and move it; forces wait).
2. New optional resource `TimeLimits { max_scale }` up to 64. Above what the machine can
   run, the runners run as many ticks as fit the frame and report the speed reached; the
   simulation is the same either way. Lockstep peers agree on the speed as they do today.
3. `time_info` operation and script value: asked speed, reached speed, game time.

**Cost.** None at speed 1. At speed N a frame costs up to N ticks, cut off at the frame's
share (default 8 ms on a screen, 4 ms in a headset).

**Done when.** In a paused test scene a held object follows a scripted hand and a
character on `WhilePaused` keeps animating, with the paused world's hash parts unchanged;
speed 64 on a small scene and on one that cannot keep up give the same hash at the same
tick; the headset loop holds its rate while fast forward is asked (simulated headset).

## CORE-12 Modules that rest by name

- Status (CORE-12): open; waits for a game's ask (see decision 0810's long-skip note).
- Tier: Opus. Size: M. Wave: 3.
- Needs: nothing.
- Decision numbers: 0876.
- Touches: `crates/engine-core/src/time.rs`, `crates/engine-core/src/sim.rs`, each module
  crate's `add_systems` (one run condition), a new test file in `crates/engine-cli/tests/`.

**Today.** `TimeControl.paused` stops `Stage::Logic`, `Stage::Physics` and `Stage::Effects`
whole, a game's own systems with them. A game that wants long stretches of time to pass by
running a cheap summary step of its own, one tick per long step, has no way to rest the
engine's heavy modules (physics, fluid, crowds, weather, scatter growth) while its own
systems run.

**Build.**
1. New optional resource `ModuleRest { names }`: module names (`Module::name`) whose
   systems skip their stages. It is saved and hashed, and like a pause it takes hold from the
   next tick (decided once at a tick's start, decision 0340's rule), so every tick is wholly
   rested or not on every peer.
2. Each module's stage systems get one run condition on its own name. A resting module's
   state is untouched: no step, no wake-up work, no drift of its clocks; it continues on
   waking as if those ticks had not been.
3. Scripts and operations read and write it like `TimeControl`; `engine-sdk` exports it.

**Cost.** One resource lookup per module per tick; none without the resource.

**Done when.** A scene with physics, fluid, a crowd and weather rests each module for
1,000 ticks and wakes it: its hash parts are unchanged across the rest; the same run on 1
and 4 threads and through a save in the middle ends on the same hash; a lockstep session
rests and wakes on the same tick on every peer.
