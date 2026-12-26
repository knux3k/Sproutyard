# Roadmap: crowds of individuals (places of their own, nearby rows, looks)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-24 (decision 0820), when a god game asked for cities of
hundreds of people, thousands across a world, who each live their own life: their own home,
work, friends and quarrels. NAV-5's crowd rows, CORE-10's slow systems, KIT-20's workers and
ANI-8 and ANI-10's crowd drawing carry most of it. Three limits are left, planned here. The
packages belong to the navigation (NAV) and animation (ANI) areas and keep their rules; this
page holds them because `navigation.md` and `animation.md` have no spare decision numbers.
Decision numbers: 0821 to 0829 are set aside for these packages and named on each one's
`Decision numbers` line (the roadmap's own range is used up).

## Area rules

- The rules of [navigation.md](navigation.md) and [animation.md](animation.md) hold: no new
  field on `Crowd`, `CrowdKind`, `CrowdSettings` or another existing component or resource;
  work on the job pool writes only its own result, merged in a fixed order; a new per-tick
  cost gets a budget test and a stability mode.
- **Mechanism, not meaning.** The engine moves rows, finds who is near whom and draws copies
  with the values it is given. Personalities, ties, moods, clothes and dye are the game's:
  no package here names one.
- **Nothing changes for today's crowds.** A crowd that never uses a package's calls writes
  the same `Crowd::state` text, so it hashes the same, and costs the same within noise. A
  `CrowdDraw` without the new values draws the same image.
- **Behaviour in the hash, looks out of it.** Where a row is going is simulation: it is
  written into `Crowd::state`. How a copy looks is presentation: never in the state text,
  never read by a system.
- **The headset frame.** 11.1 ms at 90 Hz with other systems beside the crowd: each package
  states its cost on 4 cloud cores in a release build.

**Today** (main at a7de1f7): a crowd has at most 64 goals (`MAX_GOALS`) and keeps 16 flow
fields (`MAX_FIELDS`), each a Dijkstra over every cell of the area: right for many rows
heading for a few places, not for each row heading somewhere of its own. A row's index is
kept across bands, take and put, saves and snapshots; a new row takes the lowest free slot,
so a game that keys its own tables by row index tells a reused slot by an id it writes into
the row's tag or numbers (decision 0820; no package). `crowdCount` with `near` scans every
row for each question and returns only a count. A `CrowdCopy` carries one tint.

## Order

NAV-8 first (the game's first need), then NAV-9 (small, independent), then ANI-12. NAV-8 and
NAV-9 both edit `crates/engine-nav/src/crowd.rs`: one thread at a time.

## NAV-8 Rows with places of their own

- Status (NAV-8): done 2026-12-24, PR 541, level usable, Windows hashes pending
- Proof (NAV-8): `cargo test -p engine-nav --test crowd_own` (300 rows round a wall, followers, refused targets, 1 and 4 threads, a snapshot with rows waiting, round ground); `cargo test -p engine-nav --lib crowd_graph`; `engine_budgets crowd_own_budgets` (2,000 rows, each tick the fastest of four identical runs: mean 2.0 ms, p99 3.0 ms, worst 3.5 ms of NAV-8 work, under 4 ms; one plain run on the shared container reads 4 to 7 ms worst from its stalls; all arrive by 300 s); stability mode `nav-crowd-own`; every crowd example and the drift scene hash as before. Linux cloud container.
- Unchecked (NAV-8): Windows hashes; drawn copies on the headset; a crowd over 10,000 rows with own targets.
- Tier: Opus. Size: M. Wave: 2.
- Needs: NAV-5, NAV-7 (round ground).
- Decision numbers: 0821, 0822.
- Touches: `crates/engine-nav/src/crowd.rs` and a new file beside it, `search.rs` (read
  only), `crates/engine-agent/src/crowd.rs`, `CrowdAccess` in `crates/engine-core/src/module.rs`,
  the script host and typings, `engine_budgets`, the stability suite.

**Why.** Hundreds of rows each head for a different door, workplace or person and change
their mind through the day. A goal per destination runs out at 64, and a field per goal
costs a whole-area Dijkstra.

**Method** (decision 0821). A capped number of route searches per tick from a first-come
queue, each through a graph of the grid's 16 by 16 cell tiles (doorways between tiles, costs
inside them) that the crowd builds in slices; smoothed to corners; the row walks corner to
corner and the last stretch straight to the target. Chosen over shared road or district
fields because the engine has no districts a game draws, and over more flow fields because
a field costs every cell of the area. The plan's plain capped A* was measured at 8 to 10 ms a
search through walls, so the tile graph replaced it (0821).

**Build.**
1. A row's own target beside the shared goals: a point, another row of the same crowd, or an
   entity (followed by its `Transform`). Calls: Rust `send_row`, operation `crowd_send`
   (rows or a filter), script `engine.crowdSend(crowd, row, target)`. A shared goal set
   again (`crowdGoal`, `crowdGoalRow`) ends the own target. The row's goal reads as none.
2. Rows waiting for a route wait in one queue per crowd, in the order they asked (pinned:
   calls in tick order, then rows the tick re-queues in row order); a row keeps its place
   when its target changes while it waits. Each tick takes up to a capped number from the
   front, searches them on the job pool and writes the routes back in queue order. Optional
   resource `CrowdRouteSettings` (searches per tick, cells per search, re-route distance,
   graph tiles per tick).
3. A followed row or entity that moves further than the re-route distance from where the
   route ended puts the row back in the queue; it walks the old route meanwhile. A target
   that is gone ends the walk as blocked. A changed area re-queues every own route.
4. Band 1 and far rows walk the corners as they walk fields; far rows go in groups of one.
5. State: the target goes into `Crowd::state` only for rows that have one (a flag in the
   row's status number), so other crowds write today's text. Routes and the queue are
   runtime, saved in the module's bytes after today's (read with `take_from_bytes`), so an
   old snapshot still loads.

**Cost.** 2,000 rows with 2,000 different targets, a tenth changed every second: stated in
the pull request as mean and worst tick, inside 2 ms and 4 ms on 4 cores.

**Done when.** 2,000 rows with 2,000 different destinations, a tenth changed every second,
all arrive round walls; no tick goes over the stated budget; the same hash on 1 and 4 threads
and after a snapshot taken with rows waiting; the same on flat and round ground; a crowd with
shared goals only keeps its pinned hashes and its budget; a stability mode; the round-worlds
skill names the calls.

Later (decision 0826, no package): on a 512 m area the tile graph's open tiles take a
closed form, obstacle moves make the graph again only round them, rows sent where they stand
arrive at once, and small batches stay off the job pool. Proof: `cargo test -p engine-nav --lib
graph` (closed form against the search, part against whole); `cargo test -p engine-nav --test
crowd_own` (a moved post with a snapshot mid-build; a save right after a load); timing `cargo
test --release -p engine-nav --test crowd_cost -- --ignored --nocapture`. Linux cloud container.

Later (decision 0827, no package): many rows, each to its own point, in one call: Rust
`add_rows_at`, `send_rows_each`; scripts `engine.crowdAddMany`, `engine.crowdSendMany`; the
operations' `crowd_add` `points` and `crowd_send` `to_points`. A batch is checked whole first.
Proof: `cargo test -p engine-agent --test crowd_many`.

Later (decision 0828, no package): cost boxes are painted again only where they changed, and tell
their changed cells to the tile graph. Proof: `cargo test -p engine-nav --test cost_boxes`.
Crowd rows go round dear cells and take roads (decision 0829; same test file).
A row's pace is times its kind's speed (decision 0950; `--test crowd_pace`).

## NAV-9 Who stands near whom

- Status (NAV-9): done 2026-12-24, PR 548, level usable, 0.5 ms on uncontended cores pending
- Proof (NAV-9): `cargo test -p engine-nav --test crowd_near` (answers equal a scan over every row, flat as rows walk on four threads, round, taken-out rows, refusals); `cargo test -p engine-agent --test crowd_near` (a script asks about 500 rows in one call; the operation); `engine_budgets crowd_near_budgets` (500 questions in 10,000 rows with the build: median 0.7 to 0.9 ms on 4 shared cloud cores, budget 1.0 ms; the 0.5 ms asked is not met there, decision 0823). Linux cloud container.
- Unchecked (NAV-9): the 0.5 ms on uncontended cores; Windows.
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: NAV-5.
- Decision numbers: 0823.
- Touches: `crates/engine-nav/src/crowd.rs`, `CrowdAccess`, `crates/engine-agent/src/crowd.rs`,
  the script host and typings, `engine_budgets`.

**Why.** A game asks every second or so which rows stand near each of several hundred rows
(who meets whom, who quarrels). Today that is one scan of the whole crowd per question.

**Build.** One shared lookup per crowd: rows bucketed by a fixed cell, built at most once
between two changes of the rows and only when asked; runtime, never saved, never in the hash.
Calls: Rust `near_rows`, operation `crowd_near`, script `engine.crowdNear(crowd, rows,
radius, max)`: for each row asked, up to `max` rows within `radius` metres, nearest first,
row index breaking ties, taken-out rows left out. Distances are through space (round ground
too).

**Cost.** 500 questions in a crowd of 10,000 rows: under 0.5 ms with the build, stated.

**Done when.** The answers equal a brute-force scan's on a seeded crowd, flat and round; the
cost above holds; a script asks for 500 rows in one call.

## ANI-12 Crowd copies that look like individuals

- Status (ANI-12): done 2026-12-24, PR 553, level usable, GPU time on hardware pending
- Proof (ANI-12): `cargo test -p engine-cli --test animation -- look` (GPU, lavapipe): 1,000 knights each with its own second colour, fade, patch and hidden parts in the same 16 draws and 3,251 instances as without, against reference `knight-crowd-looks.png`; `CrowdLooks` with plain copies gives the plain image; one copy's look near, mid and far against `knight-crowd-looks-{near,mid,far}.png`, the card with the look within 0.4 % of pixels of the plain card's agreement with the far mesh; every earlier crowd reference image unchanged. `cargo test -p engine-nav --test crowd_looks` (a row's look reaches its copy, out of the hash, kept by a snapshot, bad looks refused). Cost: instance 60 to 76 bytes; card part buffer about 2 MB for the knight bake (decisions 0824, 0825); `engine_budgets crowd_draw_budgets` 10,000 copies both eyes: 1.29 ms before the change, 1.36 to 1.58 ms after without looks, 1.33 ms with every copy dressed (the shared container is over the 1 ms budget either way; GitHub's release run judges). Linux cloud container.
- Unchecked (ANI-12): GPU time on real hardware and the headset; Windows; a game shader reading the look block.
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-8, ANI-10.
- Decision numbers: 0824, 0825.
- Touches: `CrowdCopy` in `crates/engine-core/src/spatial.rs`, a new component beside
  `CrowdDraw`, `crates/engine-render/src/renderer/crowd.rs`, `crowd_atlas.rs`,
  `shaders/crowd.wgsl`, `shaders/crowd_card.wgsl`, the crowd module's draw hook.

**Why.** Two copies of one bake differ only in tint, scale and clip.

**Build.**
1. A small fixed set of values per copy (decision 0824), on `CrowdCopy` beside `up` and like
   it set by hooks, not scene files: a second colour with its strength, a fade, a patch and
   the place it goes, and a mask of hidden parts. All zero but the fade (1) is today's copy.
2. Optional component `CrowdLooks` beside a `CrowdDraw`: which of the model's parts take the
   second colour, the part names the hide mask's bits stand for (up to 32), a patch image
   (a strip of square patches) and the places a patch may go (rectangles of the model's
   texture coordinates). The second colour multiplies the base colour on its parts as the
   tint does elsewhere; a patch is laid over the base colour where its place's rectangle is.
   A hidden part's vertices are moved out of view in the vertex stage.
3. The crowd module's hook gives each row the look the game set: Rust `set_row_look`,
   operation `crowd_look`, script `engine.crowdLook`. Kept in the crowd's runtime and its
   saved bytes, never in `Crowd::state`.
4. Image cards keep the colours and the fade: with `CrowdLooks`, the atlas records which
   pixels belong to second-colour parts (decision 0825 picks how, and states the memory).
   Patches and hidden parts stay on meshes only.
5. No extra draw per copy: the values ride in the instance the copy already has.
6. A layout that can grow (decision 0824 writes it down): the look values sit in their own
   block of the instance after today's fields, in 4-byte lanes with fixed meanings, so later
   per-copy values (shape values, part choices) are added as new lanes without moving the
   old ones. One `u32` lane is reserved for a body index (`body` on `CrowdCopy`, 0 = none),
   which the creature-bodies plan fills; ANI-12 writes 0 there. The hide mask keeps meaning
   the model's named parts that `CrowdLooks` lists.

**Cost.** The bytes the instance grows by (CPU upload and GPU) and any atlas growth, stated
per copy and per bake; render CPU for 10,000 copies within ANI-8's budget.

**Done when.** 1,000 copies of one bake show different colours, fades, patches and hidden
parts in the same number of draws as today; near, mid and far agree in a reference image;
the added memory and GPU cost per copy are stated; copies that use none of it give today's
reference images.

**Later, not planned now.** A game shader on crowd copies (the look values are laid out so it
can read them as they are); engine-made ids for rows.
