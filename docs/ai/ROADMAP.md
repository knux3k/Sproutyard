# Roadmap: from here to a full engine

Written 2026-12-02 against main at `f552035` (decision 0330); refreshed the same day, after
Wave 0 landed (decision 0331), on 2026-12-06 with 58 packages done (decision 0332),
the same day for ten optional world modules (decision 0333), on 2026-12-11 for round
worlds and worlds shaped by hand (decision 0334), and on 2026-12-17 for round worlds that
match flat lands (decision 0335). It
lists what a full game engine still needs, cut into
packages one session-sized thread can take, each with the model tier that fits it. This
page is the index. A thread doing a package reads the first five sections here, then one
area page: its "Area rules" and its own package. Nothing else.

## Take a package

1. Read START-HERE.md's always-read set, the next four sections here, then in your area
   page "Area rules" and your package. Read the code under "Touches". Skip other packages.
2. Check it is free: its status line says `open`, and no open pull request has a title
   that starts with its ID.
3. Check every package on its "Needs" line is `done` on main. If one is not, stop and say
   so. A need with a condition ("for the drawing part", "optional", "if ...") holds back
   only that part: build the rest and name the part in your status line (step 7). A need
   that names the owner (a review, a choice, a session) is asked as an open question
   ("Tiers and when to stop") while you build what does not depend on it.
4. Claim it: make your branch, push a first commit, open a draft pull request titled
   `ID: package title`. The open pull request is the claim.
5. Build what "Build" says and meet every line of "Done when". The package is the
   specification. Where it is wrong or cannot be met, see "Tiers and when to stop". Main
   moves while you work, and work outside the roadmap lands on it too: where main already
   has a part of your package, build on that, never a second copy, and correct your
   package's text. A rename, removal or changed shape of anything promised follows
   [COMPATIBILITY.md](COMPATIBILITY.md); `sproutyard docs` refuses it otherwise.
6. Decisions: one record per real choice, using the numbers on your "Decisions" line (a
   file `NNNN-short-title.md` in `docs/decisions/`, first line `# NNNN: Title`). Unused
   numbers stay unused. Add no row to DECISIONS.md. Out of numbers: add the lowest spare of
   your area that no "Decisions" line lists to your own line (a test keeps every number
   with one package).
7. Finish with the skill `engine-finish-change`, and in the same pull request write your
   record under your own package, as three lines that start at the status line:
   - `- Status (ID): done YYYY-MM-DD, PR N, level slice` (or `usable`), adding
     `OWN-n pending` when a person or device still has to check something, and
     `<part> pending` for a part step 3 held back;
   - `- Proof (ID): ...`: the commands, tests, hashes or images that prove it, and the
     class of machine they ran on;
   - `- Unchecked (ID): ...`: what was not checked, when there is something.
   Keep them under 800 bytes together; detail belongs in the pull request. Add nothing to
   the shared lists ("Shared files" below).
8. Merge when CI passes (RULES.md rule 3), after one last check. CI saw your branch with
   main as it was at your last push, and a merge without conflicts can still break what is
   checked over the whole repository (generated pages, promised names, size budgets). So
   try the merge on your machine first: skill `engine-finish-change`, "Right before
   merging". The full suite and the package jobs then run on main. One run can cover
   several merges, and a run shown as cancelled was replaced by a later one: leave it.
   Read the first run that finishes with your merge in it. A failure the run before did
   not have, in what you changed, is yours: fixing it comes before anything else. Any
   other failure goes in your report with the name of the failing job.
9. Report in under ten plain lines: what a game can do now, and what is still unchecked.
10. A part that a status line calls `pending` is finished the same way, once what it waited
    for is on main: claim it with a pull request titled `ID: <part>`, build or check it,
    take `, <part> pending` off the status line and add to the proof line.

## Rules every package follows

- Opt-in. A scene without the new component or resource runs, hashes and draws exactly as
  before. The drift hash, every pinned hash and every reference image stay as they are.
- Never add a field to an existing component or resource: that changes the hash of every
  scene that has it. Add a new optional component beside it.
- Decide first: simulation or presentation. What differs per player or machine (bindings,
  language, quality, volume, window size) is presentation. It never enters the state hash
  and no system reads it. A system that needs something from the host asks through a
  resource the host fills (the pattern is `WindowControl`, decision 0174).
- What comes from a device or a person enters as recorded input, so recordings replay.
- Every feature has a headless proof: a number, a hash or a reference image, and a
  stability mode if it runs per tick (RULES.md rule 14). What only a person or a device can
  check is listed as unchecked; the package still lands.
- Operations are the interface. An agent can use and check all of the feature through
  operations whose output is bounded (2 KB by default).
- Scenes stay flat lists of entities. Larger structures (prefabs, tile maps, graphs,
  timelines) are their own files that a component names, validated at load with stable
  error codes that name the file.
- Prove a feature on a new variant scene. Never edit a proof game or a pinned example.
- Adding is free; renaming or removing follows the compatibility promise
  ([COMPATIBILITY.md](COMPATIBILITY.md)).
- CODE-RULES.md holds: no `unsafe` without the owner's review, no `unwrap` or `expect`
  outside tests, plain flat data. Say in the decision how the change does on the four
  focuses (FOCUSES.md).

## Shared files: how not to collide

Many threads work at once. These rules keep their pull requests from meeting in one line.

| File | Rule |
| --- | --- |
| STATE.md, SESSION-LOG.md, DECISIONS.md, STATUS.md, FOCUSES.md, the gap table in PROOF-SCENES.md | A package does not edit them. Its record is under its own package (step 7) and stays there: results are read from the status board (decision 0331). |
| UNVERIFIED.md, the files under `docs/ai/proofs/`, `roadmap/owner.md` | The same, with one exception: add or change a line there where your own package tells you to (it narrows a named line, records a measurement table, or lists commands for the owner). |
| Your area page | Only under your own package: the status, proof and unchecked lines, and an "Open question". |
| `crates/engine-agent/src/lib.rs` | Put operations in an existing file's list when the group exists. A new file adds one `pub mod` line in alphabetical place and one line in `builtin_ops` beside its group, never at the end. |
| `crates/engine-agent/tests/budgets/` | Listing sizes are pinned per group of tools and per skill, one file each (decision 0725). Edit only the files of the groups and skills you grew: the rounded new size and a `#` line saying why (`SPROUTYARD_BLESS=1` writes the sizes). The core ceilings in `output_budget.rs` need a decision. |
| `crates/engine-agent/src/engine.rs` | One line per new module in `EngineBuilder::standard`, behind its cargo feature, beside the module it builds on. |
| `Cargo.toml` files | Lists are one entry per line: add yours in alphabetical place. |
| The crate map in ARCHITECTURE.md | A new crate's row goes directly below the crate it builds on, not at the end. |
| The stability suite file | Insert a mode after the mode of the most related scene, never as the last element. |
| `Cargo.lock`, `docs/ai/reference/` | Generated. Never merge by hand: on a conflict take main's copy, finish the merge, then run `cargo build` or the docs command and commit. |
| Files many packages extend (test files, the script prelude and typings) | Add beside related entries, never at the end of the file. |
| Skills | The description budget is full. Add to a skill's body within its limit, or a page once AI-8 has landed. Where a package says "a skill", read it this way. |
| Hot code files (the renderer, the window loop, `crates/engine-core/src/sim.rs`) | Put new code in a new file and add one call. The lanes in [roadmap/queue.md](roadmap/queue.md) keep one thread at a time in each. |

When your pull request conflicts: fetch main, merge it into your branch (do not rebase a
pushed branch), run the docs command, rerun what failed, push.

Runners are shared too. A push to a pull request starts four jobs of 11 to 15 minutes and
cancels those of the push before it, so push when there is something to check, not after
every edit. A failed `CI gate` on a commit that is no longer your newest is that cancelled
run, not a fault. The soak takes twelve runners for up to an hour: leave it to its nightly
run, and start it by hand only when no pull request is waiting for a check.

Main is shared as well. When your check fails in a test you did not touch, look at main
before you look for a cause: the newest CI runs there and the open pull requests. If main
fails the same test, the thread that step 8 names is fixing it. Do not fix it a second
time in your pull request, and do not push until its fix has landed: every push takes four
runners that the fix is waiting for. Say so in your report, then merge main.

## Tiers and when to stop

- Sonnet: the pattern already exists in the repository and "Done when" is mechanical.
- Opus: a design inside one subsystem, invariants that are easy to break (determinism,
  hashing, GPU state), or code on a hot path.
- The top tier writes and refreshes this plan. It does not build packages.
- Sizes: S fits one session, M two to four, L five to ten. Nothing larger exists; a package
  that grows is split by its owner: the rest becomes a new package below it, with the next
  free ID and a spare decision number of its area and a status line of its own.

Stop and write "Open question (ID)" under your package, with what you found and the
choices you see, when: the package would need a new field on an existing component; a
pinned hash or reference image would change; `unsafe`, a C library or a paid service is
needed; "Done when" cannot be met as written; the work is twice its stated size; or another
package's files must change. Push what is done as a draft, report, and stop. An open
question about money, publishing or the goal is the owner's; the rest are for the plan
refresh, or for an Opus thread when the package was Sonnet.

## Status board

```bash
grep -rh "^- Status" docs/ai/roadmap/ | grep -v ": open"    # done, blocked, dropped
grep -rh "^- Status" docs/ai/roadmap/ | grep "pending"      # parts and checks left over
grep -rh -A2 "^- Unchecked" docs/ai/roadmap/                # not yet checked, by package
awk '/^##+ [A-Z0-9]+-[0-9]+ /{h=$0} /Wave: 0\./{print h}' docs/ai/roadmap/*.md   # a wave
```

Status values: `open`; `done DATE, PR N, level L`, then any `, X pending`; `blocked: reason`;
`dropped: reason`.
Work in progress is the list of open pull requests whose titles start with a package ID.

## Areas

| Prefix | Page | Decisions | Covers |
| --- | --- | --- | --- |
| CORE | [core.md](roadmap/core.md) | 0340-0359; modules that rest 0876 | time control, inactive entities, prefabs, scene composition, live edits, curves, slow systems; modules that rest by name (CORE-12) |
| SCR | [scripting.md](roadmap/scripting.md) | 0360-0374 | script API gaps, imports, cost and errors, checks, game-defined components |
| REN | [rendering.md](roadmap/rendering.md), [rendering-2.md](roadmap/rendering-2.md) | 0380-0409 | lights, edges, materials, post effects, sky, decals, baked light, game shader gaps, weather from above; shader snippet library, stylised surfaces |
| FRM | [frame.md](roadmap/frame.md), [bodies.md](roadmap/bodies.md) | 0410-0424; bodies 0841 | smooth motion, hitches, cameras and views, frame cost, render debugging |
| WLD | [world.md](roadmap/world.md), [world-2.md](roadmap/world-2.md), [water-cycle.md](roadmap/water-cycle.md), [bodies.md](roadmap/bodies.md), [water-towns.md](roadmap/water-towns.md) | 0425-0439; water cycle 0801-0809; WLD-26 0845; WLD-29 0929; big changes 0877; far ground 0892 | shapes, paths, terrain, scatter, water, blockouts, world cells, weather; round worlds, ground stores, scatter as state, world recipes; a closed water cycle (also PHY-19, PHY-20); big world changes without a hitch (WLD-27); ground that changes far from every player (WLD-28); far views of things that move (WLD-29) |
| TWO | [two-d.md](roadmap/two-d.md) | 0440-0449 | tile maps, sprites, 2D lights and helpers |
| ANI | [animation.md](roadmap/animation.md), [crowd-lives.md](roadmap/crowd-lives.md), [bodies.md](roadmap/bodies.md), [water-towns.md](roadmap/water-towns.md) | 0450-0469; crowds of individuals 0821-0829; bodies from parts 0831-0849; swimming 0928 | a real character, graphs, events, IK, retargeting, ragdolls, timelines; copies that look like individuals; bodies from shared parts, shape per copy, stepping; swimming |
| PHY | [physics-nav.md](roadmap/physics-nav.md), [water-towns.md](roadmap/water-towns.md) | 0470-0484; places on water 0921-0925 | characters, platforms, vehicles, shapes, fluids, grid modules on round worlds, structures in stages and pieces; long waves, surge, loaded floats, ropes, structures that ride (PHY-21 to PHY-25) |
| NAV | [navigation.md](roadmap/navigation.md), [crowd-lives.md](roadmap/crowd-lives.md), [bodies.md](roadmap/bodies.md), [water-towns.md](roadmap/water-towns.md) | 0485-0494; crowds of individuals 0821-0829; rows in the air 0843-0844; on water 0926-0927 | navigation on flat worlds and in 2D, crowds; rows with places of their own, who stands near whom; rows that leave the ground; crowds over moving platforms, swimmers and boats |
| AUD | [audio.md](roadmap/audio.md) | 0495-0509 | mixdown, mixer, one-shots, reverb, made sounds, music flow |
| INP | [input.md](roadmap/input.md) | 0510-0519 | rebinding, pointer, text entry, pads, hands, gestures |
| UI | [input-ui.md](roadmap/input-ui.md) | 0520-0539 | fonts, layout, widgets, focus, menus |
| AST | [assets.md](roadmap/assets.md), [cad.md](roadmap/cad.md) | 0540-0564; CAD 0791-0799 | hot reload, importers, formats, generation, porting tables, packs, pool, asset bench; STEP models from CAD |
| NET | [network.md](roadmap/network.md), [network-2.md](roadmap/network-2.md), [network-3.md](roadmap/network-3.md) | 0565-0584; shared worlds 0811-0819 | real sockets, rollback, relay, servers, replays, desync reports; server-authoritative play (NET-11 to NET-16); eight players in large shared worlds (NET-17 to NET-24) |
| PLT, XR | [platforms.md](roadmap/platforms.md) | 0585-0609 | macOS, web, Android, devices; headset cost, hands, standalone |
| SHP | [shipping.md](roadmap/shipping.md) | 0610-0629 | settings, crash reports, icons, stores, CI for games, variants, mods |
| TLS | [tools.md](roadmap/tools.md), [tools-2.md](roadmap/tools-2.md) | 0630-0654 | nightly soak, debug shapes, profiles, diagnostics, state diff, fuzzing |
| AI | [ai-first.md](roadmap/ai-first.md) | 0655-0679 | agent benchmark, output budgets, orientation, kits, starters, skills |
| KIT, TPL | [kits.md](roadmap/kits.md), [kits-2.md](roadmap/kits-2.md) | AI spare | gameplay kits and starter templates |
| L10N, A11Y | [l10n-a11y.md](roadmap/l10n-a11y.md) | 0680-0694 | languages, captions, checks and filters, input options |
| DOC | [docs-releases.md](roadmap/docs-releases.md) | 0695-0704 | compatibility promise, migrations, manuals, releases |
| OWN | [owner.md](roadmap/owner.md) | - | what only the owner can do, grouped into sessions |
| SAF | [game-safety.md](roadmap/game-safety.md) | 0931-0936 | games written by any model: a map of the game made by the engine, findings, approval by a person, confined reads and addresses, a build with no network or keys, a review pack |
| several | [round-worlds.md](roadmap/round-worlds.md) | lent spares | round worlds that match flat lands: ground for crowds, fine water, ground everywhere, water and clouds drawn, far views, crowd cards, heap growth, the SDK's file layer |
| - | [queue.md](roadmap/queue.md) | - | what to start first and which packages may run side by side |
| - | [modules.md](roadmap/modules.md) | - | the optional world modules (terrain, large worlds, crowds, hands, time, weather, saves, mods, sound): rules, seams, order |

Numbers 0330 to 0339 belong to this plan and its refreshes. 0375 to 0379 lay between two
areas and went to world packages in the third refresh (decision 0333). The packages of the
fourth and fifth refreshes hold spare numbers lent by other areas (decisions 0334, 0335);
the first lines of each page say which. Work outside the roadmap takes
the next free number from 0705 and adds a row to DECISIONS.md.

## The target

"Full" does not mean every feature of the largest engines. It means: a person working with
agents can take any common kind of game from an idea to a build that players install,
without changing the engine, and an agent new to the project succeeds at ordinary tasks.
The owner's goal is to be the better choice for making games with AI. Measured by:

| Measure | Today | Moved by |
| --- | --- | --- |
| Kinds of game a starter can make and prove winnable | 2; a third touches one folder (AI-6) | the kits and templates |
| Features at "usable" or "proven" in STATUS.md | about half are "slice" | every package |
| A new agent's success and cost on fixed tasks | the benchmark exists (AI-1); no run with a real model yet | OWN-5, then AI-11, TLS-4, AI-9 |
| Platforms supported by the rule in the platforms page | Windows, Linux | PLT |
| Frame and tick budgets, and the lead on the realistic scene | held (PERFORMANCE.md) | FRM, TLS-11 |
| Trust: long runs, same hashes everywhere, old files load | the nightly long run was green on schedule on 2026-12-05 (TLS-1); old files are frozen fixtures (TLS-9) | TLS-12, TLS-16, DOC-2 |

The gaps that stop a real game soonest, in order, on 2026-12-06 (decision 0332): a game
has no ready menus, and a script cannot load a save (UI-6, SCR-7); nothing moves along a
curve and no state crosses a scene change (CORE-7, CORE-5), which most kits wait for; there
are two kits and two kinds of starter game (the kits and templates); a character has
clips but no graph (ANI-2); an agent that asks why something is not there gets no answer,
and its listings grow with the engine (TLS-4, AI-11); sky and edges are thin (REN-8,
REN-2); sprites do not animate (TWO-2); generated models are measured by hand (AST-9); and
no run with a real model has been made (OWN-5). Finished packages closed the others that
stood here: script checks and sounds, pause, fonts, layout, widgets and focus, settings and
crash reports, smooth motion, many lights, post effects, cameras, tile maps, a real
character, live edits, the first kits and the benchmark harness.

## Waves

- Wave 0: repairs, and what many packages wait for. TLS-1, SCR-1, SCR-2, PHY-1, NAV-1,
  AUD-1, AUD-2, AUD-3, WLD-1, AST-11, AI-3, AI-8, DOC-1.
- Wave 1: what a small real game needs end to end: prefabs, pause, fonts and menus,
  settings, crash reports, a real character with a graph, tile maps, kits, diagnostics.
- Wave 2: depth in every area, the kits and the templates.
- Wave 3: reach: more platforms, baked light, mods, models inside a game.

A wave is an order of importance, not a date. A package may start as soon as its "Needs"
are done. Since the second refresh the order inside and across Waves 1 and 2 is the one in
[roadmap/queue.md](roadmap/queue.md): Wave 1 was more than half done, and what unlocks the
kits and templates sits in Wave 2.

## Not planned, or waiting on the owner

- A GPU vendor's closed upscaler: ruled out by the owner.
- Running generation models on the owner's machine: not now. Providers stay cloud APIs.
- A modelling tool of our own: after the engine.
- Console ports in the open repository (PLT-5 documents the seams instead).
- Node-graph visual scripting: agents write text. Where a graph is the natural form
  (animation, timelines, dialogue) it is a data file.
- Matchmaking services, anti-cheat, voice chat, very large shared worlds (many players in
  one world; a large world for one session is planned, see the modules page); any service
  the project would have to run.
- Virtual geometry and fully dynamic global light: baked light, probes and ray tracing
  cover this engine's scale.
- Waiting on the owner: content for AST-4, and the sessions in the owner page. The first
  release was approved on 2026-12-06; DOC-5 covers the ones after it.

## In flight outside the roadmap

The editor workstream (decisions 0130 to 0139): the editor view and the chat-first window
(Sproutyard Studio, decision 0131, pull request 191) are on main. It owns the window
loop's editor parts and the editor overlay. Roadmap packages serve it with operations (see
"The editor" in the tools page) and do not add panels.

Game projects built on the engine fix the gaps they meet in pull requests of their own.
The first, pull request 120 (screen UI scaled from a reference size, decision 0322), is on
main and is the first part of UI-2 (see there). Since then: game shaders with frame
values, light functions, stereo and backdrops (decisions 0706 to 0714), and one-off work
taken off the frame (0708, 0712, 0713, 0716), which AST-8 builds on. Such work looks in
the roadmap first, as START-HERE.md says, so that a package and a fix do not build the
same thing twice.

## Keeping the plan true

- Refresh the plan when most of a wave is done, when AI-1 has results, when three
  packages stop for the same cause, or when the queue page's "Start next" table is used
  up. The refresh reads the status board, the `Unchecked`
  lines and the open questions; corrects packages that finished ones have overtaken; adds
  packages for what they found; rewrites the queue page; and records what changed in one
  decision (0331 to 0339). It copies no result into another file: a package's record stays
  under its package (decision 0331). Its first input is the list of benchmark tasks that
  failed in the newest real run (`agent_bench`, `bench/README.md`; runs in
  `docs/ai/proofs/agent.md`).
- Anyone may correct a fact in a package (a path that moved) in their own pull request.
  Changing what a package builds is an open question or a refresh.
- The earlier plan is history in `docs/history/WORKSTREAMS.md`, outside the read path
  (decision 0701, which lists its follow-ups that no package covered).
