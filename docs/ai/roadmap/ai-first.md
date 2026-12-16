# Roadmap: built for agents (AI)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0655 to 0679 (spare: 0671 to 0679; kits
and starter templates in [kits.md](kits.md) take from the spare when they make a real
choice).

This area is the reason the engine exists. Other engines add an assistant to an editor made
for hands. Here the agent is the first user: it must find its way in a project in a few
calls, be told why something failed, and spend few tokens doing it.

## Area rules

- Count bytes. Everything an agent reads costs context: tool lists, results, skills, docs.
  A package here states the bytes before and after.
- Measure with a fresh agent, not with the author. A feature the author finds clear and a
  new session cannot use is not done (AI-1 is the measure).
- Work for every agent (RULES.md rule 1): plain files, the CLI with `--json`, and MCP. No
  feature may need one vendor's client.
- A model never runs inside a tick. Anything a model produces enters a game as recorded
  input or as files written between runs, so replays stay exact.
- Calling a model costs the owner money. Tests use a scripted stand-in; real runs are owner
  sessions ([owner.md](owner.md)).

## AI-1 Agent benchmark: does a fresh agent succeed?

- Status (AI-1): done 2026-12-02, PR 152, level usable, OWN-5 pending
- Proof (AI-1): `cargo test -p engine-cli --test agent_bench` (5 tests, cloud Linux, debug, no GPU): the stand-in passes all 8 tasks in `bench/`, doing nothing fails all 8, a protected-test edit, half a change, too many calls and too much time fail; a `sproutyard op` command's call is counted from `SPROUTYARD_CALL_LOG`. Format: `bench/README.md`. Decisions 0655, 0656.
- Unchecked (AI-1): no run with a real model yet (OWN-5); MCP call logging shares the CLI path but no test drives an MCP client; tick-time shares are noisy on a loaded machine; `starter` setup tried with one brief.
- Tier: Opus. Size: M. Wave: 1.
- Needs: AI-3. Real runs need the owner (spending).
- Decisions: 0655, 0656.
- Touches: a new file in the agent crate, a new top-level folder of tasks,
  `docs/ai/proofs/agent.md`.

**Why.** The goal is to be the better choice for making games with an AI. STATUS.md says
what is built. Nothing says whether a new agent, given a plain request, gets a working
result, or what it costs. Without that number the roadmap cannot tell which package helped.

**Build.**
1. A task file (`*.task.json`): how to make the starting project (a starter template and
   seed, or a fixture folder), the request in the words a person would use, the checks
   (scenario tests, queries, `project_validate`, a frame-time limit), limits on calls and
   time, and what may not be edited (the checks themselves).
2. Eight first tasks across the kinds of work: add a mechanic, fix a planted bug with a
   failing test, find why something is invisible, make a slow scene meet its budget, port a
   small script from another engine, find and place an asset, add a pause menu, change an
   unfamiliar medium-sized project.
3. `agent_bench`: prepares each task in a temporary folder, runs the configured agent
   command (none by default) through `engine_host::spawn` with the MCP server recording
   calls, then runs the checks. The report has pass or fail, calls, errors by code, bytes
   returned to the agent, time, files changed, and tokens when the agent reports them.
4. A scripted stand-in agent (a list of operations) proves the harness in CI with no model.
5. Checks test behaviour, not text, and each task has seeds held back from its examples.

**Done when.** The stand-in passes and fails where it should in CI; one real run per model
tier is recorded with date and engine commit (owner session); the roadmap's refresh step
names the tasks that fail as its first input. More tasks are Sonnet S packages added at
each refresh.

## AI-2 Output budgets for every operation

- Status (AI-2): done 2026-12-03, PR 178, level usable
- Proof (AI-2): `cargo test -p engine-agent --test output_budget` (7 tests, cloud Linux, debug): 73 read operations under 2 KB on the showcase and a 10,000-entity scene, 2,000 errors in 1.3 KB, listing sizes pinned (core 102 KB, now the MCP default), a core client finds and calls `anim_pose`, `ops_stats`. Decision 0657. Drift hash unchanged.
- Unchecked (AI-2): no real MCP client run (`McpServer::call`); a game's own operations; success answers of anim, nav and audio operations (called with inputs that mostly error).
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0657.
- Touches: `crates/engine-agent/src/mcp.rs`, `crates/engine-agent/src/lib.rs`, a new
  test beside `crates/engine-cli/tests/doc_budget.rs`.

**Today.** 108 operations. `sproutyard ops` prints 264,725 bytes; `--brief` 23,696. The MCP
server lists every tool unless `--tools` narrows it, and `--lean` drops output schemas.
No test limits what one call returns.

**Build.**
1. A budget test: every read operation is called with default input on the showcase scene
   and on a 10,000-entity scene and must stay under its stated bytes (2 KB unless it says
   why). Lists page with a cursor; results accept `select`; errors are capped with a count.
2. Limits on the listing itself: description length per tool, total bytes per preset,
   recorded in the test.
3. Discovery without the full list: a small operation in a core group that finds operations
   by words and returns names with one line each, and one generic way to call an operation
   that is not listed. Then decide whether `core` becomes the default listing (a behaviour
   change: record it).
4. A bounded call log per server: calls, errors by code and bytes per operation, readable
   through one operation, so a person or AI-1 can see what cost the most.

**Done when.** The budget test covers every operation or lists its exemption with a reason;
the `core` listing's size is pinned; a client started with `core` can find and call
`anim_pose` without restarting.

## AI-3 Orientation: know a project in four calls

- Status (AI-3): done 2026-12-02, PR 128, level usable, prefab copies pending
- Proof (AI-3): `cargo test -p engine-agent --test orient` (5 tests, headless, no GPU, cloud Linux): all four answers under 2,048 bytes and byte-equal on repeat for the showcase scene and a 10,000-entity scene; describe fixtures for in view, out of view, behind a wall, no camera. Skill `sproutyard-inspect-scene` starts with them. Decision 0658.
- Unchecked (AI-3): that a fresh agent finds its way faster (AI-1); prefab copies collapse only after CORE-4; hidden share uses model boxes, not exact shapes; no real model or headset check.
- Tier: Sonnet. Size: M. Wave: 0.
- Needs: none. Unlocks: TLS-2, AI-1, AI-10.
- Decisions: 0658.
- Touches: `crates/engine-agent/src/project.rs`, `crates/engine-agent/src/observe.rs`.

**Today.** `observe_tree` lists every entity, paged; `observe_query` filters. Nothing
summarises, so an agent in an unknown project pages through hundreds of entities.

**Build.**
1. `project_overview`: scenes with entity counts, scripts, assets by kind and size, input
   actions, tests, settings and open problems.
2. `scene_summary`: counts by set of components, named entities, cameras, lights, bounds,
   scripts in use. Copies of one prefab collapse to one line with a count once CORE-4 lands.
3. `scene_find`: by name pattern, component, script path or region; ids with one line each.
4. `observe_describe`: what a camera shows now: visible entities with screen rectangle and
   distance, how much of each is hidden, screen UI texts, and what lies just outside.

**Done when.** Each stays under 2 KB by default on the showcase scene and on a
10,000-entity scene, and is the same on every run; `observe_describe` matches fixtures (in
view, out of view, behind a wall); the skill `sproutyard-inspect-scene` starts with them
(`sproutyard-build-scene` has no room until AI-8 lands).

## AI-4 Many agents, one project

- Status (AI-4): done 2026-12-13, PR 446, level usable
- Proof (AI-4): `cargo test -p engine-cli --test many_agents` (three agents in three clones claim, see each other's claims after a fetch, add entities with one id and merge through the driver: ids renumbered, parent moved, scene validates and runs twice the same; a field changed two ways stops git with both values); `cargo test -p engine-agent --lib merge::` (7 pinned cases). Cloud Linux, debug.
- Unchecked (AI-4): Windows (CI only); real agents; ids kept outside `SceneRef` fields; game types without a registry entry.
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-4 (prefab links are references to keep).
- Decisions: 0659, 0660.
- Touches: `crates/engine-agent/src/merge.rs` (new), `crates/engine-agent/src/handoff.rs`,
  `crates/engine-core/src/copy.rs`, the CLI's `scene merge`.

**Today.** Scenes are canonical JSON, so text merges often work. New entities take the next
id (`crates/engine-agent/src/edit.rs`), so two branches that each add one produce the
same id. Claims are files (decision 0161) that another branch cannot see until merged.
UNVERIFIED.md says no game has been worked on by several real agents.

**Build.**
1. `merge_scene`: a three-way merge by entity id, component and field. Both sides adding
   the same id is solved by renumbering one side and fixing references to it (parents,
   prefab links, ids held in component fields). A field changed two ways is a conflict
   reported with both values, never chosen silently.
2. A merge driver a project can switch on for `*.scene.json` (`project_init` writes the
   attribute and prints the one configuration command). It works for local merges; hosting
   sites do not run it.
3. `handoff_status` reads claim files on every fetched remote branch, so agents on
   different branches see each other.
4. A proof with three scripted agents on three branches editing one scene.

**Done when.** Pinned merge tests pass (add and add, different components, edit against
delete, id collision, parent links); the merged scene validates; `sproutyard-handoff`
describes the flow.

## AI-5 Kits: gameplay parts that are ready to use

- Status (AI-5): done 2026-12-02, PR 159, level usable
- Proof (AI-5): `cargo test -p engine-cli --test kits` (compiled-in lists match `kits/`,
  `kit.json` under 1.5 KB, `kit_list` under 2 KB, a new project adds both kits by operation
  and passes their three scenario tests with images, an edit survives `kit_add` again, a
  deleted file comes back, the pickups count survives save and load);
  `cargo test -p engine-agent --lib kits` (a newer file goes beside an edit). Cloud Linux
  container, lavapipe.
- Unchecked (AI-5): Windows (CI only); the maze and platformer templates do not use kits
  yet (AI-6); 2D sprite versions of the prefabs.
- Tier: Opus. Size: M. Wave: 1.
- Needs: CORE-4, SCR-1, SCR-2. Unlocks: UI-6 and every kit in [kits.md](kits.md).
- Decisions: 0661, 0662.
- Touches: a new top-level kits folder, a new file in the agent crate,
  `crates/engine-starter/src/template.rs` (how files are embedded).

**Why.** Health, pickups, doors, cameras and enemy behaviour are rewritten for every game,
and an agent spends most of its turns on them. A tested part costs one call.

**Build.**
1. A kit is a folder: prefabs, scripts that other scripts can import, pooled or generated
   art and sound with their records, a scenario test, and `kit.json` (name, version, one
   line of purpose, parameters, the actions and components it needs).
2. `kit_list`, `kit_info`, `kit_add`. Adding copies the files into the game; the game owns
   them and may edit them. `marionette.json` records name, version and file hashes, so
   `kit_status` can tell edited files from untouched ones and an update never overwrites
   an edit (it writes the new file beside it).
3. Kits are embedded in the binary so adding works offline.
4. The bar every kit meets is in [kits.md](kits.md), "Area rules".
5. Two kits ship with the framework to prove it: KIT-1 (health and damage) and KIT-2
   (pickups). This package builds both and sets their status lines with its own.

**Done when.** A new project gets both kits by operation and its tests pass; an edited kit
file survives an update; `kit_list` stays under 2 KB; `sproutyard-make-game` uses kits.

## AI-6 Starters for more kinds of game

- Status (AI-6): done 2026-12-06, PR 206, level usable
- Proof (AI-6): `cargo test -p engine-cli --test starter` (8 tests, cloud Linux, debug, no GPU): one digest (`5eeb4f0b0702c74c`) over six made games and the interview and brief answers is the same before and after the move; the make flow is 3 calls, maze 381 bytes sent and 5,830 read, platformer 360 and 5,569 (ceilings 460 and 7,000). `cargo test -p engine-starter`: every folder registered, each entry keeps the contract, shared files name no template. `sproutyard ops` schemas unchanged. Decisions 0663, 0664.
- Later (AI-6): decision 0717 moved the digest to `1da5b425b0aef998` (both templates use the menus kit: title scene, pause menu, 4 tests per made game); the flow now reads 6,566 (maze) and 6,305 (platformer) bytes.
- Unchecked (AI-6): no third template yet (TPL-1 to TPL-10 first test "own folder and one line"); the digest is first checked on Windows on main.
- Tier: Opus. Size: M. Wave: 1.
- Needs: AI-5. Unlocks: the templates in [kits.md](kits.md), TLS-7.
- Decisions: 0663, 0664.
- Touches: `crates/engine-starter/src/`.

**Today.** `sproutyard make` knows two templates, maze and platformer, written in Rust,
each with an autopilot that proves the level can be won (decision 0150).

**Build.** A template becomes data plus one small proof function: the kits it uses, a
level generator, the win rule and the goal a playtest checks. The interview, asset lookup
and test writing stay shared. The two existing templates move to this shape first with
unchanged output (pinned hashes), then new ones are added as their own packages.

**Done when.** Maze and platformer make the same games as before; adding a template touches
only its own folder and one registration line; the make flow's cost in calls and bytes is
recorded.

## AI-7 Models inside a running game

- Status (AI-7): done 2026-12-16, PR 473, level slice, OWN-5 pending
- Proof (AI-7): `cargo test -p engine-cli --test ask` (6 tests, cloud Linux, debug, no GPU): `examples/talking-keeper.scene.json` answered by the mock, its recording replays to the same hash with no provider; fallbacks by `when` and in turn; per-minute, token and offline fallbacks; `ask.no_budget`; player text only with the notice on screen; a bad answer refused in the simulation. `cargo test -p engine-ask`. Decision 0665.
- Unchecked (AI-7): no live provider call (OWN-5); a window waits for a live answer between ticks (no worker thread yet); packaged games and lockstep peers with asks untried.
- Tier: Opus. Size: M. Wave: 3.
- Needs: SCR-1; the owner for any live provider call.
- Decisions: 0665, 0666.
- Touches: a new optional crate, `crates/engine-providers/src/lib.rs` (the text kind).

**Why.** Characters that talk, a game master that reacts, levels that adapt. RULES.md rule
5 keeps it off unless a game opts in.

**Build.** A request goes out from a script or module between ticks; the answer comes back
as a recorded input event at a later tick, so a recording replays without the model. Each
game sets budgets (requests per minute, tokens, money) and a scripted fallback used when
the budget is spent, the network is away or the game runs in a test. Answers are data to a
schema the game declares, validated before they enter. Nothing a player types reaches a
provider unless the game says so on screen.

**Done when.** A talking-character example runs with the mock provider; its recording
replays to the same hash with the provider removed; budgets and the fallback are tested;
the package refuses to start when a game opted in but set no budget.

## AI-8 Skills that scale

- Status (AI-8): done 2026-12-02, PR 130, level slice
- Tier: Sonnet. Size: M. Wave: 0.
- Needs: none. Unlocks: every package that must teach an agent a procedure.
- Decisions: 0667.
- Touches: `crates/engine-agent/src/skills.rs`, `crates/engine-cli/tests/skills.rs`,
  `.claude/skills/engine-add-skill/SKILL.md`.

**Today.** 26 skills. Their descriptions use 5,999 of the 6,000 bytes allowed (the owner
chose to keep that limit), and several bodies sit just under their own limit. This roadmap
adds about forty procedures. They cannot each have a description.

**Build.**
1. A skill folder may hold pages beside `SKILL.md`. `SKILL.md` stays short: when to use it,
   the core loop, and one line per page.
2. `skills_get` gains `page`; `skills_install` copies pages to both targets; the test
   checks pages as it checks bodies (operation names, flags, types, paths), caps each
   page, and refuses a page no `SKILL.md` names.
3. `engine-add-skill` says: a new feature adds a page or a line, not a description.
4. Move the overflow of `sproutyard-add-rust-code` and `sproutyard-multiplayer` into pages
   as the example (the two fullest skills that no Wave 0 package edits). Do not rename or
   regroup skills here: other packages are editing them. Regrouping into about twenty area
   skills is a second pull request at the next plan refresh.

**Done when.** The skills test passes with the new checks; an installed game receives the
pages; at least 500 bytes of description budget are free again.

- Proof (AI-8): `cargo test -p engine-cli --test skills` (page checks, folder check,
  install and `skills_get` with `page`); descriptions use 5,487 of 6,000 bytes (513 free);
  decision 0667. Run on a Linux cloud machine.
- Unchecked (AI-8): that a real agent opens a page from its one line in `SKILL.md`; the
  descriptions were shortened by hand, so whether each still triggers on the same tasks is
  untested.

## AI-9 Every agent, not one client

- Status (AI-9): done 2026-12-06, PR 243, level slice, OWN-4 pending
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: AI-8.
- Decisions: 0668.
- Touches: `crates/engine-agent/src/mcp.rs`.

**Today.** The MCP server offers tools only. No real client has been connected
(UNVERIFIED.md).

**Build.** Skills, their pages and the scene schema as MCP resources; the core loops of the
main skills as MCP prompts; progress and cancel for long operations (generation, package
build, performance and stability runs); a notice when a project's own operations change
the tool list. Each is tested with the SDK's client in a test. A check list for one session
with a real client goes to [owner.md](owner.md).

**Done when.** The scripted client reads a resource, runs a prompt, sees progress and
cancels a long run; listing sizes stay inside AI-2's limits.

- Proof (AI-9): `cargo test -p engine-agent --test mcp_client` (the SDK's client reads a
  skill, a schema type and every prompt, sees `perf_sim` progress, cancels a 3,000,000-tick
  run and sees it recorded as `agent.cancelled`, gets the tool-list notice after
  `set_engine`); resources/list 10,121 of 12,000 bytes, prompts/list 1,453 of 2,000;
  `--test output_budget` unchanged; decision 0668. Linux cloud machine.
- Unchecked (AI-9): any real client (OWN-4); the 2026-07-28 `subscriptions/listen` path of
  the notice (tests use the handshake); cancel of `generate_run`, `package_build` and
  `stability_run` (a stop waits for the running target or mode run).

## AI-10 Looking with numbers

- Status (AI-10): done 2026-12-12, PR 412, level usable
- Proof (AI-10): `cargo test -p engine-agent --test observe_look` (the four fixtures raise exactly their codes; pixels per entity, paging, changed regions against a reference; a session keeps its state hash; sheet hash pinned), unit tests in `observe_look.rs` (answer under 2 KB), `agent_e2e`; drift hash unchanged. Cloud Linux, software Vulkan. Decision 0669.
- Unchecked (AI-10): the sheet is `views` on `observe_screenshot`, not an operation `observe_sheet`, and nested answer parts are untyped in the schema: the core listing has about 500 bytes left. No hardware GPU or Windows run; the pinned hash may differ on another driver; entities past the 512 nearest are not counted.
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: FRM-7, AI-3; TLS-2 for labels.
- Decisions: 0669.
- Touches: `crates/engine-agent/src/observe.rs`.

**Why.** Looking at a picture costs many tokens and an agent often cannot say what is wrong
with it. Numbers are cheap and exact.

**Build.**
1. `observe_look`: for a view, brightness (mean and spread), share of pixels clipped to
   black or white, five main colours, pixels covered by each visible entity, contrast of an
   entity against what is around it, size and contrast of UI text, and warnings with codes:
   black frame, one flat colour, an object under a stated pixel count, text too small,
   contrast too low.
2. `observe_sheet`: several views (cameras, times or debug views) tiled into one labelled
   image, so one picture answers what eight did.
3. A comparison with a reference image that returns the changed regions as rectangles.

**Done when.** Fixtures (black frame, blown-out frame, tiny object, low-contrast text) raise
exactly their codes; a sheet's hash is pinned on the software GPU; `sproutyard-light-scene`
works from the numbers first and the picture second.

## AI-11 Answers that keep fitting as the engine grows

- Status (AI-11): done 2026-12-06, PR 227, level usable
- Proof (AI-11): cloud Linux, debug: `cargo test -p engine-agent --test output_budget` (8 tests, no exemption left; a twin of each of the 151 operations, every group pages under 2 KB) and `--lib` (twice today's 162 types, kits 2x and 20x); `-p engine-starter` (genre choices at 2x and 12x templates); `-p engine-cli --test agent_e2e --test skills --test starter` (digest and flow bytes unchanged). `project_schema {}` 2,232 to 940 bytes, `ops --brief` 615. Core listing limit 111,000. Decision 0670.
- Unchecked (AI-11): no real MCP client run; a game outside the repository that read every type name from one `project_schema` call now pages.
- Tier: Opus. Size: S. Wave: 1.
- Needs: AI-2.
- Decisions: 0670.
- Touches: `crates/engine-agent/src/project.rs` (`project_schema`),
  `crates/engine-agent/tests/output_budget.rs`, `crates/engine-cli/tests/agent_e2e.rs`.

**Why.** AI-2 bounded every answer at 2 KB. Within four days three packages raised a limit
by hand, because one answer lists every type: `project_schema` passed 2 KB with REN-5's
seven resources, with UI-4's components and again with FRM-3's, and is now allowed 3 KB.
`ops --brief` must stay under a tenth of the full listing and has about 200 bytes left.
The kit and template lists will grow with every kit and template still to come. An answer
whose size follows the number of things in the engine is paid by every agent in every
project, and a limit that is raised each time is no limit (second plan refresh, decision
0332).

**Build.** Listings take the shape the orientation answers have: a summary first (groups
with counts, under 1 KB), then one group or one name per call, paged. Apply it to
`project_schema`, the brief operation listing, `kit_list` and the template list. Inputs
that exist keep working (COMPATIBILITY.md); where the promise forbids making a default
answer smaller, the summary is a new input and the skills use it. Take these operations
out of the exemption list in `output_budget.rs`. A test registers twice today's types,
operations and kits and holds the same limits.

**Done when.** No listing has an exemption for its size; the doubled test passes; the
skills that begin with these calls use the summary; the make flow's recorded bytes (AI-6)
do not rise.

**Later, not planned now.** Voice control of the editor, training or fine-tuning models on
engine data, agents that play-test with vision models (TLS-7 covers play without one).
