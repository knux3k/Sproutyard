# Roadmap: scripting (SCR)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0360 to 0374 (0371 is lent to KIT-12, 0373 to WLD-11, 0372 and 0374 are used).

## Area rules

- Scripts are deterministic: no clock, no `Math.random`, `libm` math (ARCHITECTURE.md). A new
  call must give the same result on every machine and after save and restore.
- Every new call needs four things in the same change: the host function in
  `crates/engine-script/src/lib.rs`, the wrapper in `crates/engine-script/src/prelude.js`,
  the typing in `crates/engine-script/src/typings.rs`, and a test in
  `crates/engine-cli/tests/script_e2e.rs`. Then regenerate the reference docs and update
  the skill `sproutyard-write-script` (body limit 4,000 bytes: replace, do not append).
- Values cross between Rust and the script engine through `crates/engine-script/src/convert.rs`
  (decision 0271). The text path stays the reference; a fast path is tested against it.
- The script budgets in `crates/engine-cli/tests/engine_budgets.rs` (`script_budgets`) must
  still pass. The state hashes of the proof games (`crates/engine-cli/tests/proof_scenes.rs`)
  must not change; do not edit the proof games' scripts in these packages.
- No new `unsafe`. `crates/engine-script/src/lib.rs` is on the reviewed list for its typed
  array calls only (`crates/engine-cli/tests/repo_hygiene.rs`).

## SCR-1 Script API gaps

- Status (SCR-1): done 2026-12-02, PR 122, level usable
- Proof (SCR-1): `cargo test -p engine-cli --test script_e2e` (one test per call with refusals, scene change); fmt, clippy, full `cargo test`, drift hash unchanged; Linux cloud container.
- Unchecked (SCR-1): Windows run (CI after merge); `tsc` type check of the new typings.
- Tier: Sonnet. Size: M. Wave: 0.
- Needs: none. Unlocks: CORE-1 (script example), CORE-3, CORE-4, CORE-5, CORE-7, AI-5, UI-6.
- Decisions: 0360.
- Touches: the four script files in the area rules, `crates/engine-core/src/module.rs` (query
  hooks), `crates/engine-physics/src/game.rs`. Collides with: SCR-2 (same crate, other
  functions; whoever merges second merges main first).

**Why.** A game written only in scripts cannot do several basic things, and each proof game
worked around them (gaps G2, G3 and G12 in PROOF-SCENES.md).

**Today.** `engine.resource(name)` reads; nothing writes a resource, so a script cannot change
scene (`SceneChange`), lock the cursor or quit (`WindowControl`), or change lighting. No game
script in the repository sets either. `engine.spawn` cannot pass starting state. `entity.set`
replaces a whole component. Another entity's `state` reads as `{}`. Scripts have
`engine.raycast` only, although physics has `overlap`, `shape_cast` and `raycast_all`.

**Build.**
1. `engine.setResource(name, value)`: validated by the same code as the `resource_set`
   operation, visible to later readers in the same tick, refused with the usual codes.
2. `engine.spawn(components, name, state)` and `engine.clone(source, overrides, name, state)`:
   the new entity's first `start` sees `state`.
3. `entity.patch(name, partial)`: plain objects merge field by field, arrays and other values
   replace; the result is validated like `set`.
4. `entity.state` of another entity: a frozen copy of its `ScriptState` as of its last
   finished turn, parsed on first use. Writing throws `script.read_only_state`. Only
   `self.state` is writable.
5. `engine.overlap(shape, at, options)`, `engine.shapeCast(shape, from, direction, max, options)`
   and `engine.raycastAll(origin, direction, max, options)`: add hooks beside `RayCaster` in
   core, registered by physics; results ordered by distance, then id. Shapes and layer masks
   use the names the `observe_overlap` and `observe_shape_cast` operations use.

**Done when.**
- One test per call, including a refused value for each, and a scene whose script changes
  scene with `SceneChange` and closes the window request with `WindowControl`.
- Typings and reference docs regenerated; the skill shows `setResource` and `patch`.
- Budgets and proof hashes unchanged.

**Not in this package.** One-shot sounds (AUD-3). Pointer position (INP-2). Children and tags
(CORE-3). Prefab spawning (CORE-4).

## SCR-2 Imports between script files

- Status (SCR-2): done 2026-12-02, PR 126, level usable
- Proof (SCR-2): `cargo test -p engine-script --test imports` (shared helper, helper
  chain, cycle, one instance per file, inlined = imported `state_hash`, five refusal codes,
  helper error at its TypeScript line, reload `changed`/`reached`, spawned script, `tsc`);
  `script_e2e` agent reload and packaged-game smoke. Cloud Linux container.
- Unchecked (SCR-2): Windows paths (CI only); a full `package_build` release build of a game
  with imports (the smoke test copies `read_game`'s files beside the test binary).
- Tier: Opus. Size: M. Wave: 0.
- Needs: none. Unlocks: AI-5 (kits), AI-6.
- Decisions: 0361, 0362.
- Touches: `crates/engine-script/src/lib.rs` (`declare`, `reload`),
  `crates/engine-script/src/strip.rs`, `crates/engine-agent/src/script.rs`. Collides
  with: SCR-1 (see there).

**Why.** Shared code is copied into every script today (gap G13). Kits and templates cannot
exist without one place for shared code, and copies cost tokens every time an agent reads
or changes them.

**Today.** Each `Script.path` file is stripped by oxc and declared as its own module
(`JsModule::declare` in `declare`). No resolver or loader is set, so an `import` fails.

**Build.**
1. Relative imports only: `./x` or `../x`, with or without `.ts`, resolving to a `.ts` file
   inside the project (the folder with `marionette.json`, or the scene's folder when there is
   no project). An import that leaves it is refused (`script.import_outside`). No bare names,
   no dynamic `import()`, no packages.
2. A resolver and loader on the script runtime: read, strip with `strip`, declare, with the
   same fuel guard that entity scripts get while a module's top level runs.
3. One module instance per file per script host. Top-level `let` or `var` in any module is
   hidden state that a save does not keep: report it as a warning (`script.module_state`)
   from loading and from `script_reload`. Do not refuse it.
4. Hot reload follows imports: changing a helper reloads every script that reaches it, and
   the result lists them.
5. An error inside a helper names the helper's file and line.

**Done when.**
- A test scene with two scripts sharing a helper, a helper importing a helper, and a cycle.
- The same logic inlined and imported gives the same `state_hash`.
- Missing file, import outside the project and a syntax error in a helper each give a stable
  code and the importing file.
- `package_build` output runs a game that uses imports (the packager already ships every
  project file; add the smoke test).
- A type-check test with `tsc` (skipped when it is not installed, like the existing ones).
- Skill updated.

**Not in this package.** Imports in job TypeScript (`crates/engine-jobs-ts/src/compile.rs`
is a separate compiler; open a follow-up). JSON imports.

## SCR-3 Script cost and script errors

- Status (SCR-3): done 2026-12-02, PR 136, level usable
- Proof (SCR-3): allocations per tick in the six proof games 383-646 to 101-285 (crystal-ward -46%, rest physics, decision 0363); 1,000 moving scripts 19,526 to 2,091; hashes unchanged; `script_budgets` allocation budget; two `script_e2e` tests (error file/line/column/entity and repeat count; `observe_stats` `scripts: true`); 4-core cloud VM.
- Unchecked (SCR-3): Windows run (CI after merge); tick time change (container noise too high).
- Tier: Opus. Size: M. Wave: 1.
- Needs: SCR-1 and SCR-2 merged (same files).
- Decisions: 0363, 0364.
- Touches: the script crate, `crates/engine-agent/src/observe.rs`,
  `crates/engine-cli/tests/engine_budgets.rs`, `docs/ai/proofs/performance.md`.

**Why.** FOCUSES.md lists "script games allocate 900 to 2,200 times per tick" as an open
performance gap, and decision 0271 says allocations were not measured again. An agent also
needs to see which script is slow and exactly where one failed.

**Today.** Each turn turns `self.state` into JSON text and compares it with the last text
(`__run` in the prelude). Each `engine.find` or `engine.query` result is a new object.

**Build.**
1. Measure first: allocations and time per tick for the six proof games with the counting
   allocator (`crates/engine-host/src/alloc.rs`). Put the table in the proofs file.
2. Cut the largest sources. The method is yours; the rule is fixed: whenever anything
   outside the script stage reads `ScriptState`, `ScriptTimers` or `ScriptInbox` (hash, save,
   snapshot, observe, another script), the bytes equal what today's code would hold.
3. Errors: a script error names the TypeScript file, line and column of the source as
   written, and the entity id and name. A script that fails every tick is logged once with a
   count (logs stay bounded, MEMORY-AND-CRASHES.md).
4. `observe_stats` gains per-script-file time and turn counts when asked (`scripts: true`),
   paged and sorted by time.

**Done when.**
- Allocations per tick in the proof games fall by at least half against step 1, or the
  decision says what blocks it; every pinned hash is unchanged.
- An allocation budget joins `script_budgets`; the `Proof` line carries the new numbers.
- A test pins an error's file, line and column for a script and for an imported helper.
- The skill `sproutyard-find-slowdown` names the new `observe_stats` option.

## SCR-4 Script check before running

- Status (SCR-4): done 2026-12-02, PR 157, level usable
- Proof (SCR-4): `cargo test -p engine-cli --test script_e2e script_check` (fixture folder with one file per code, paging, `tsc` type error, proof games, examples and both starter templates report nothing); fmt, clippy, full `cargo test`, drift hash unchanged; Linux cloud container, `tsc` present.
- Unchecked (SCR-4): Windows `tsc.cmd` start; names held in variables are not followed.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: SCR-2 (follows imports).
- Decisions: 0368.
- Touches: `crates/engine-script/src/strip.rs` (reuse the parser), a new file in the script
  crate, `crates/engine-agent/src/script.rs`.

**Why.** An agent finds a misspelled component name only by running the game and reading an
error. The typings catch it, but only where `tsc` is installed. A built-in check saves a run
and its tokens for the most common mistakes.

**Build.** Operation `script_check` (files or the whole project, paged): parse with oxc and
report with file, line and code
- syntax errors;
- a string literal passed to `get`, `set`, `has`, `patch`, `engine.query`,
  `engine.resource` or `engine.setResource` that is not a registered type (with the nearest
  name as the fix);
- a member of `engine` that does not exist;
- a file that a `Script` component names with no exported `update` (a helper that is only
  imported needs none);
- the `script.module_state` warning from SCR-2;
- when `tsc` is on the machine and `types: true` is passed, its errors too (run through
  `engine_host::spawn`); otherwise the output says types were not checked.
`project_validate` runs the cheap checks.

**Done when.** A fixture folder with one file per problem gives exactly the expected codes;
the six proof games and both starter templates report nothing; reference docs regenerated;
the script skill says to run it before `scene_run`.

## SCR-5 Game-defined components and events

- Status (SCR-5): done 2026-12-10, PR 340, level usable
- Proof (SCR-5): `cargo test -p engine-cli --test game_data` (sample `examples/game-data`, Health and Pickup: validation codes, `observe_query` `where`, save and restore in the same and a fresh sim, typings and `script_check`, an event heard by ids 10 then 11 one tick later); `engine-core` unit tests `game_data` (a scene without declared components hashes as before); `game_component_budgets`; stability mode `game-data`; Linux cloud container, no GPU.
- Unchecked (SCR-5): the release timing of `game_component_budgets` (26 ms debug) is read from CI; values cross as JSON text, no typed fast path yet.
- Tier: Opus. Size: L. Wave: 2.
- Needs: SCR-1, SCR-2. Unlocks: richer kits (AI-5), editor panels for game data.
- Decisions: 0365, 0366, 0367.
- Touches: core registry and scene validation (`crates/engine-core/src/registry.rs`,
  `crates/engine-core/src/scene.rs`), the script crate, `crates/engine-agent/src/project.rs`.

**Why.** A script game keeps all its data in `self.state`, one JSON blob per entity. Nothing
validates it, `observe_query` cannot filter on it, and one script cannot ask "every entity
with health". Games with their own Rust modules have real components (decision 0062); script
games need the same without Rust.

**Build.**
1. A project file (suggested `components.json` beside `marionette.json`) declares data
   components: a name and typed fields (number, integer, boolean, string, vector, entity
   reference, lists of those) with defaults and descriptions.
2. They appear in scene files under their own names and are validated like built-in types.
   In the world they live in one built-in component holding a sorted map, so the core stays
   free of game types. Names may not shadow built-in types.
3. `get`, `set`, `has`, `patch`, `engine.query`, `observe_query` (`with`, `where`) and the
   generated typings (`script_types`) know them. `project_schema` lists them apart.
4. Events: `engine.listen(kind)` in `start` records interest on the entity (hashed);
   `engine.emit` then also delivers the event to listeners as `onEvent(self, event)` on the
   next tick, in id order. Engine events in the `EventLog` can be listened to as well.

**Done when.** A sample project with `Health` and `Pickup` components passes tests for
validation errors, queries, save and restore, and typings; an event reaches two listeners in
id order one tick after it was emitted; a scene without declared components hashes exactly
as before; a budget test covers 1,000 entities with two game components; skill and
reference updated.

**Not in this package.** Systems written in TypeScript that run once per tick over a query
without an entity (open question for the plan refresh after wave 1).

## SCR-6 Imports in job TypeScript

- Status (SCR-6): done 2026-12-11, PR 354, level usable
- Proof (SCR-6): `cargo test -p engine-jobs-ts --test imports` (two jobs share a helper, bits equal to the pasted copy, same exports; helper edit reloads both; cycle; four `script.import_*` codes; helper errors and traps at its line; same bytes without imports); `jobs_ts_e2e`; `tsc --noEmit --strict` on a job with a helper and a cycle (by hand); existing job modules byte-identical; `jobs_ts_bench` unchanged; drift hash unchanged; Linux cloud container, no GPU.
- Unchecked (SCR-6): Windows paths (CI only); imports through `engine.jobs.run` from a script (same library, no own test).
- Tier: Opus. Size: S. Wave: 2.
- Needs: SCR-2 (its rules for paths, cycles and error codes).
- Decisions: 0369.
- Touches: `crates/engine-jobs-ts/src/compile.rs` and what it calls, the skill
  `sproutyard-write-job`.

**Why.** SCR-2 gave script files imports and left jobs out, because a job is compiled to
WebAssembly by its own compiler. Two jobs that need the same helper (a hash, a noise
function, a clamp) each carry a copy (first plan refresh, decision 0331).

**Build.** A job file may import functions and constants from another job TypeScript file by
a relative path, under SCR-2's rules. Imported code is compiled into the job's own module,
with no linking at run time, so a job stays one module with the same exports. The compile
cache key covers every imported file. An imported file must stay inside the job subset; the
error names the file and the line.

**Done when.** Two jobs share a helper file in a test and give the same results as with the
helper pasted in; editing the helper recompiles both; a cycle compiles and works, each file
merged into the job's module once, as in SCR-2; a missing file fails with
`script.import_missing` naming the importing file; the job benchmarks do not move; the skill
says how.

**Open question (SCR-6), answered 2026-12-11 by the project owner: choice 1.** "A cycle ...
fail[s] with SCR-2's codes" could not be met as written: SCR-2 has no cycle code, and a
cycle is allowed there (decision 0361; `crates/engine-script/tests/imports.rs`, "A cycle:
each file imports the other"). Choices were (1) follow SCR-2: a cycle compiles, each file
merged once; (2) refuse cycles with a new code `jobts.import_cycle`; (3) give a cycle an
existing SCR-2 code, which changes its meaning (RULES.md rule 11). The owner chose (1): job
files behave as script files do; "Done when" above is corrected to it (decision 0369).

## SCR-7 Scripts load a save and read the slot list

- Status (SCR-7): done 2026-12-06, PR 221, level usable, OWN-4 pending
- Proof (SCR-7): `cargo test -p engine-cli --test script_e2e` (checkpoint load has the save's hash in `scene_run` and a `test_run` scenario; damaged slot answers -2 and play goes on; a slot menu recording replays to the session's hash beside another slot folder; no host: only an event, lockstep peers agree); `engine-save` host unit tests; drift hash unchanged; Linux cloud container, no GPU.
- Unchecked (SCR-7): F9 and `--saves` in a real window with a person (OWN-4); `{save:}` text drawn on screen; a recording across a migrated load (module state dropped, so it does not replay from the start).
- Tier: Opus. Size: S. Wave: 1.
- Needs: nothing. Unlocks: the save slot screen and "Continue" in UI-6.
- Decisions: 0370.
- Touches: `crates/engine-save/src/autosave.rs` (the pattern to follow), the runner
  that calls it (`crates/engine-cli/src/render.rs`), script typings.

**Why.** A script can ask for a save (`engine.emit("save_request")`, read by the
autosaver), but it cannot ask for a load or see which slots exist. A title screen with
"Continue" and a save slot menu can therefore not be written as a kit (second plan refresh,
decision 0332). The porting table still calls saving from a script a `rewrite`.

**Build.**
1. A `load_request` event that names a slot. The runner loads it after the tick that
   asked, the way a scene change happens. A load that fails (missing, damaged, from a newer
   version) leaves the game running and comes back as an event with the stable error code.
2. The slot list (name, label, tick, time saved, whether it would load) in a resource the
   host fills, refreshed after each write. It differs per machine, so it is presentation:
   out of the state hash. Decide and record how a recording replays a menu that read it.
3. Typings, and the porting rows for saving and loading turned to `script`.

**Done when.** A scenario saves at a checkpoint, changes the world, loads from a script and
has the hash of the save; a damaged slot gives the event and the game goes on; a recording
of a session that opened the slot menu replays to the same hashes on a machine with other
slots; what a headless run and a lockstep session do with a load request is recorded and
tested.
