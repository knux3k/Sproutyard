# Roadmap: what to start next

Part of [ROADMAP.md](../ROADMAP.md). Rewritten 2026-12-06 by the second plan refresh
(decision 0332), for whoever hands out the work. It is the most short-lived page of the
roadmap: each refresh rewrites it. The status board in ROADMAP.md, "Status board", always
wins over this page.

## How to start a thread

One thread takes one package (or one short chain named below). The brief is one sentence,
because the pages carry the rest:

> Take package ID in the engine repository: read `docs/ai/ROADMAP.md`, section "Take a
> package", then your package in the area page it names. Model tier: Sonnet or Opus as the
> package says. Stop and report when the package says to escalate.

For a part that a status line calls `pending`, name the part: "Finish the pending part
`<part>` of package ID ...", with the tier the package has.

Use the tier in the package. A package marked Sonnet that turns out to need design says so
under "Open question" and stops; do not raise the tier in advance. A kit or template
without a tier line is Sonnet (the kits page, "Area rules").

A claim is an open pull request whose title starts with the ID. When its thread has ended
and the pull request is still open, close it with one line before the package goes to
another thread: otherwise the package looks taken for good.

When the "Start next" table is used up before the next refresh, go on with the head of
each lane in the "Lanes" table, in the order the lanes are listed.

## How many at once

The hosting plan runs 20 jobs at a time. A push to a pull request starts four jobs of 11 to
15 minutes, and a merge about a dozen on main. Checks start without a wait for up to about
eight active threads (measured on the first day: twelve threads and a hand-started soak
made a check wait 28 minutes); beyond that they wait in line and nothing breaks.

Main turning red is the other shared cost: the Windows tests, the stability suite and the
budgets run only after a merge. Five merges turned main red between the first refresh and
this one (a budget twice, a Windows image, a Windows path, a size the physics library
refuses), each fixed by the thread that merged it. The thread whose merge is in
the first red run after a green one fixes it (ROADMAP.md, "Take a package", step 8). When
reports say main is red and no open pull request is fixing it, send that run's failing job
to the thread that merged in it before handing out more work.

A red main is cheapest when it is short: start no new threads until its next full run is
green. When the failing test is one that pull requests run too, every pull request fails
it once it has merged main, and nothing merges until the fix lands. Answer a thread that
asks about that test with the number of the pull request that fixes it.

When pushes get no checks at all (no run appears for any new commit), the fault is the
host's, not a branch's: nothing merges unchecked, threads do not push again to try, and
nothing new starts until one push is checked again.

## Where things stand

At 06:30 UTC on 2026-12-06; the status board says how things stand now.

- On main: 58 of 198 packages. All of Wave 0, and of Wave 1 everything except the
  packages named on this page.
- Handed out on 2026-12-06, before this page was written: INP-2, INP-4, REN-10, FRM-7,
  SHP-8 and TLS-12. They are not in the table below. Each still heads its lane, so nothing
  behind it in that lane starts until it has merged.
- Open pull requests: none.
- No package has stopped on an open question, and none is blocked or dropped.
- No run of the agent benchmark with a real model has been made (OWN-5). The order below
  is therefore set by the measures in ROADMAP.md, "The target", and by what unlocks the
  most, not by benchmark results.

## Start next, in this order

Every package here has its needs on main, or names the one merge it waits for. Start them
as places come free, top first.

| Package | Tier | Page | Why now | Watch for |
| --- | --- | --- | --- | --- |
| SCR-7 scripts load a save | Opus | [scripting.md](scripting.md) | small; the save slot screen of UI-6 waits for it | none |
| UI-6 menus kit | Sonnet | [input-ui.md](input-ui.md) | every game needs a title, pause and settings screen; all it needs is on main | holds back only the save slot screen until SCR-7 has merged |
| AI-11 answers that keep fitting | Opus | [ai-first.md](ai-first.md) | three packages in four days raised an answer's limit by hand; every new component meets it | `project.rs` is shared with TLS-4 and DOC-2: other operations in it |
| CORE-7 curves and tweens | Sonnet | [core.md](core.md) | KIT-4, KIT-6, UI-7 and ANI-7 wait for it | script prelude and typings are shared with INP-2: add beside related entries |
| CORE-5 scene composition | Opus | [core.md](core.md) | state that crosses a scene change; KIT-13, UI-5, AUD-7 and AST-8 wait for it | `sim.rs`: the only thread in the Tick lane |
| ANI-2 animation graphs | Opus | [animation.md](animation.md) | the last large package of Wave 1; third-person characters and three animation packages wait for it | size L: split it when it grows (ROADMAP.md, "Tiers and when to stop") |
| TLS-4 "why" diagnostics | Opus | [tools.md](tools.md) | the question an agent asks most when something does not show or move | start when FRM-7 has merged: both edit `observe.rs` |
| REN-8 sky, atmosphere, time of day | Opus | [rendering.md](rendering.md) | the outdoor look; KIT-17 waits for it | its own chain in the Renderer lane |
| KIT-7 platformer movement | Opus | [kits.md](kits.md) | first kit that is feel; TPL-7 waits for it | the platformer template's level proofs stay unchanged |
| KIT-3, then KIT-5, then KIT-14 | Sonnet | [kits.md](kits.md) | checkpoints, spawners, score and HUD: small, and four templates wait for them | one thread, three pull requests in order |
| TPL-11 physics toy | Sonnet | [kits.md](kits.md) | the third kind of game; first test of "one folder and one line" (AI-6) | the first template after AI-6 runs alone |
| REN-2 edge quality | Opus | [rendering.md](rendering.md) | next in the post chain now that REN-5 is on main | pipeline creation: not beside REN-4 or REN-6 |
| AST-9 generation without hand measuring | Opus | [assets.md](assets.md) | generated models placed by the bounds WLD-8 measures | rigging depends on the provider; spending follows the owner's caps |
| TWO-2 sprite animation | Sonnet | [two-d.md](two-d.md) | 2D games; UI-8's themed images and TWO-4 wait for it | the sprite pass in the renderer: no other 2D package beside it |
| AI-9 every agent, not one client | Sonnet | [ai-first.md](ai-first.md) | the engine is for any coding agent; resources, prompts and progress over MCP | `mcp.rs` only |
| TLS-7 automatic playtests | Opus | [tools.md](tools.md) | proves a template's level can be won without an autopilot written by hand | size L; `engine-starter` is shared with the templates: its own file |
| KIT-10, then KIT-11 | Sonnet | [kits.md](kits.md) | enemies and weapons: TPL-1 and TPL-5 wait for them | one thread, two pull requests in order |
| AUD-5 sound effects without assets | Sonnet | [audio.md](audio.md) | a game has sound with no asset search; KIT-15 waits for it | none |
| PHY-4 more collider shapes | Opus | [physics-nav.md](physics-nav.md) | terrain, glTF scenes and ragdolls wait for it | the physics crate: one thread at a time |
| NET-1 two processes, real sockets | Sonnet | [network.md](network.md) | networking has only been tested inside one process | adds a CI job: start when TLS-12 has merged |
| TLS-16 nightly alarms | Sonnet | [tools-2.md](tools-2.md) | the nightly issue says red after a green night | the two nightly workflow files only |
| TLS-3 profiles as data | Sonnet | [tools.md](tools.md) | an agent reads where a tick's time goes | start when CORE-5 and TLS-4 have merged (`sim.rs`, `observe.rs`) |
| DOC-2 migrations | Opus | [docs-releases.md](docs-releases.md) | 0.1.0 is approved: projects made with it must open in what follows | TLS-9's fixtures are its test data |
| AST-10, then AST-7 | Sonnet | [assets.md](assets.md) | pad glyphs and icons in the pool; a list of a project's assets with checks | one thread; AST-10 writes to the assets repository |
| TLS-11 performance history | Sonnet | [tools.md](tools.md) | the performance lead is held by budgets only; this shows a slow drift | start when TLS-12 has merged (`ci.yml`) |
| WLD-2 paths and swept meshes | Opus | [world.md](world.md) | rails, roads and camera paths; ANI-7 and TPL-6 wait for it | a new crate |

## Optional world modules (third refresh, decision 0333)

Nineteen packages for large simulated worlds; how they fit is in [modules.md](modules.md),
"Order". They take about four of the eight places unless the owner says otherwise. The
table above stays as it is; this one is beside it. Ready on main on 2026-12-06, in the
order to start them:

| Package | Tier | Page | Why now | Watch for |
| --- | --- | --- | --- | --- |
| CORE-8 noise helpers | Sonnet | [core.md](core.md) | head of the longest chain: terrain, then tiles, fluids on ground and weather wait for it | script prelude and typings are shared |
| WLD-11 world cells | Opus | [world.md](world.md) | terrain tiles, precision, far views, crowd bands and saves in parts wait for it | size L; one call in `sim.rs`: not beside CORE-10 or CORE-11; AST-8 is not on main, so cells load inside the waiting tick |
| CORE-10 slow systems | Opus | [core.md](core.md) | weather and far crowds wait for it | the Tick lane: after it, CORE-11 |
| INP-6 hands with any device | Opus | [input.md](input.md) | hand poses and XR-3 wait for it; needs nothing new | size L; moves grab out of the headset module: its hashes must not move; rumble waits for INP-4 |
| ANI-4 reaching and looking | Opus | [animation.md](animation.md) | hand poses and XR-3 wait for it | the Animation lane |
| NAV-4 crowds that pass | Opus | [navigation.md](navigation.md) | NAV-5 waits for it | the navigation crate: one thread at a time |
| AUD-8 many sources | Opus | [audio.md](audio.md) | needs nothing new | the Sound lane: AUD-4 and AUD-9 after it |
| AST-15 one file layer | Opus | [assets.md](assets.md) | mods and off-thread cell files wait for it | touches every loader: not beside AST-6 |
| ANI-8 many characters from baked poses | Opus | [animation.md](animation.md) | NAV-5's drawing; a renderer file of its own | after ANI-4 in the Animation lane, or beside it: different files |
| NET-6 replays | Sonnet | [network.md](network.md) | NET-10 waits for it | the Network lane, after NET-1 |

Then, as their needs land: WLD-3 (CORE-8), CORE-11 (after CORE-10), WLD-12 and SHP-10
(WLD-11), WLD-14 (CORE-10, PHY-7), SHP-7 (AST-15), ANI-9 (ANI-4, INP-6), NAV-5 (NAV-4,
CORE-10), NET-10 (NET-6), AUD-9; then WLD-9, NAV-6, REN-14, SHP-11; last WLD-13. The fluid
packages (PHY-5, PHY-7 to PHY-13, WLD-10) are queued by their own thread's plan.

## Round worlds and worlds shaped by hand (fourth refresh, decision 0334)

Eleven packages; how they fit is in [modules.md](modules.md), "Fourth refresh". The two
tables above stay as they are; this one is beside them. Ready on main on 2026-12-11, in the
order to start them:

| Package | Tier | Page | Why now | Watch for |
| --- | --- | --- | --- | --- |
| WLD-15 round worlds | Opus | [world-2.md](world-2.md) | the owner chose round terrain; PHY-15 and round recipes wait for it | size L; flat scenes keep their bytes and hashes; the terrain and cells crates: not beside WLD-13 or WLD-16 |
| REN-15 game shader gaps | Opus | [rendering.md](rendering.md) | needs nothing new; a game drawn with its own shaders meets all five | the lit shader chain: after REN-9, which changes the blended phase |
| WLD-16 ground stores | Opus | [world-2.md](world-2.md) | WLD-18 waits for it; all it needs is on main | the terrain crate: before or after WLD-15, not beside it |
| INP-7 hand gestures | Opus | [input.md](input.md) | needs only INP-6 and ANI-9, both on main | the bare-hand part waits for XR-3 |
| WLD-17 scatter as state | Opus | [world-2.md](world-2.md) | needs only WLD-4 and SHP-10 | the scatter crate alone: may run beside the terrain packages |
| PHY-16 structures in stages and pieces | Opus | [physics-nav.md](physics-nav.md) | needs only PHY-4 and PHY-11 | size L; the physics crate: one thread at a time |
| KIT-20 workers | Sonnet | [kits.md](kits.md) | NAV-5 and CORE-10 are on main | a script call the crowd lacks goes back to NAV-5 as an open question |
| AST-16 asset bench | Opus | [assets.md](assets.md) | needs only AST-7 | size L; adds a window command: check the editor workstream's open pull requests first |

Then, as their needs land: PHY-15 (WLD-15), WLD-18 (WLD-16; its round part after WLD-15),
REN-16 (REN-14).

Added on 2026-12-11 by the owner's answer to KIT-9's open question: PHY-17, a character's
shape follows its collider ([physics-nav.md](physics-nav.md); Opus, size S, needs nothing).
The physics crate: one thread at a time, so not beside PHY-16.

## Round worlds that match flat lands (fifth refresh, decision 0335)

Nine packages on [round-worlds.md](round-worlds.md), from a game that measured a round world
at scale. In the game's order of need; DOC-8 is small and may start at once beside them:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| NAV-7 crowds and paths on round ground | Opus | the game's first need; lands the scale scene the others use | the navigation crate: not beside KIT-20 |
| PHY-18 fine water on round worlds | Opus | the game's second need | size L; the fluid crate: not beside WLD-20's fluid parts |
| WLD-19 ground everywhere | Opus | the game's third need; NAV-7's far rows and a world-wide sea wait for it | the terrain crate: one thread at a time |
| WLD-20 water drawn on round worlds | Opus | the game's fourth need | its fine part after PHY-18 |
| REN-20 clouds from a round world's weather | Opus | the game's fifth need | the sky chain of the renderer lane |
| DOC-8 the SDK's scene folder and file layer | Sonnet | small; the game's data tables wait for it | the surface test lists every new name |
| WLD-21, ANI-11, TLS-17 | Opus | each has a workaround in the game today | each after NAV-7's scale scene is on main |

## CAD models (decision 0790)

Seven packages on [cad.md](cad.md), from a game that designs its buildings in CAD. The
owner chose the kernel on 2026-12-23 (the engine's own crate, from stepmesh). In this order;
AST-20 needs no STEP reader and may run beside AST-17:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| AST-17 STEP files as models | Opus | the game's first need; every other package here builds on it | size L: split it when it grows; a new crate |
| AST-20 material maps | Opus | one entity per building instead of one per material; glTF models gain too | the game shader file of the renderer lane |
| AST-18 convert once, cache and reload | Opus | a shipped game never parses STEP | `prepared.rs` is shared with AST-22: one at a time |
| AST-19 pieces, stages and colliders | Opus | roofs lifted and walls broken from the STEP file | the physics crate: one thread at a time |
| AST-21, then AST-22 | Opus | grain, wear, then levels of detail | one thread, two pull requests in order |
| AST-23 the game's buildings, measured | Opus | the game's own proof | needs the owner's machine and files |

## Eight players in large shared worlds (decision 0810)

Eight packages on [network-3.md](network-3.md), from a game with up to eight players, headset
and desktop, in one large lockstep world kept by a player or a server. All start after
decision 0775 (online-play fixes) is on main. One thread at a time in `lockstep.rs`:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| NET-17 a host that holds no slot | Opus | eight players beside a server; every proof here uses it | a host that plays keeps its bytes and hashes |
| NET-18 streamed values and poses | Opus | 8 players with 16 changing values fall 40 s behind today | one wire version; rounding pinned by a table |
| NET-19 a server that keeps its world | Opus | saves, restarts, weeks of ticks | beside NET-18 (`serve.rs`, not `lockstep.rs`) |
| NET-20 joining a big world | Opus | 5 to 8 MB snapshots made on the tick, sent in bursts | after NET-18; the host's longest tick |
| NET-22 a server reached by join code | Sonnet | NET-5's pending part | beside the others |
| NET-23 one speed, slow machines | Opus | `TimeControl` in sessions, lag events, going back | after NET-17 |
| NET-24 same bits for a big world | Sonnet | no fluid or weather scene in the matrix | runner minutes of the weekly axis |
| NET-21 sessions from inside a game | Opus | the game's menus and headset loop | last: the API of the others |

## A closed water cycle (decision 0800)

Six packages on [water-cycle.md](water-cycle.md), from a game whose lakes and rivers come
from its weather. In this order; one thread at a time in the fluid crate:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| WLD-22 warmth a game holds | Sonnet | the game's first need; WLD-23's warmer-world proof uses it | no new field on `Weather` |
| WLD-23 water in the air as a counted store | Opus | the game's second need; every other package here reports into its totals | size L: split off the round half if it grows |
| WLD-24 high ground, snow and melt | Opus | windward rain and a slow store | the ground seam reread only for changed rectangles |
| PHY-19, then PHY-20 | Opus | ground carried by water, then bends that move | the fluid step's cost; one thread in the fluid crate |
| WLD-25 ground water | Opus | springs through a dry season | WLD-16's pinned pair order |

## Crowds of individuals (decision 0820)

Three packages on [crowd-lives.md](crowd-lives.md), from a game whose people each live their
own life. In this order; one thread at a time in `crates/engine-nav/src/crowd.rs`:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| NAV-8 rows with places of their own | Opus | the game's first need | today's crowds keep their state text and cost |
| NAV-9 who stands near whom | Sonnet | small; scripts cannot answer it today | answers equal a brute-force scan |
| ANI-12 copies that look like individuals | Opus | people that differ at a glance | the renderer lane; no extra draw per copy |

## Bodies from shared parts (decision 0830)

Eight packages on [bodies.md](bodies.md), from a game whose people and animals are built from one
library of parts. ANI-13, ANI-14 and ANI-18 wait for ANI-12 and then share the crowd renderer
lane; NAV-10 waits for NAV-8 and NAV-9 in their lane:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| ANI-15 stepping for any stance | Opus | needs no renderer; may start now | poses the same on 1 and 4 threads |
| ANI-13 shape per copy | Opus | every other body package shapes through it | `body` 0 copies cost and draw as today |
| ANI-14 a body of many parts | Opus | the game's main need | welded edges meet exactly at any shape |
| ANI-16 crowd movement, ANI-17 full bodies | Opus | after ANI-13, ANI-14, ANI-15 | the swap shows no change |
| FRM-9 no hitch at first sight | Sonnet | after ANI-14 | zero late pipelines |
| ANI-18 far bodies, NAV-10 rows in the air | Opus | after their needs | card memory; hashes in flight |
| WLD-26 plants whose copies differ | Opus | any time; scatter only | the hash unchanged by looks |

## Places built on water (decision 0920)

Nine packages on [water-towns.md](water-towns.md), planned for later: none starts before a game
asks. They come after the water-cycle, crowd and body packages in the lanes they share:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| PHY-21 waves that keep their height, then PHY-22 storm surge | Opus | the others prove themselves in these seas | the default step's hashes; a woken sea's cost |
| PHY-23 floats, then PHY-24 ropes and PHY-25 structures that ride | Opus | floats first: a loaded one sinks too deep today | the same hash on Windows |
| NAV-11 crowds over moving platforms, NAV-12 swimmers and boats | Opus | after PHY-23 | one thread in the navigation crate |
| ANI-19 swimming, WLD-29 far views of things that move | Opus | last | hashes unchanged by drawing |

## Games written by any model (decision 0930)

Six packages on [game-safety.md](game-safety.md). None starts before the owner has read the
plan. SAF-1 to SAF-3 run in one lane (`engine-check`); SAF-4 may run beside them:

| Package | Tier | Why now | Watch for |
| --- | --- | --- | --- |
| SAF-1 the game map, then SAF-2 findings and the bad-game set | Opus | everything else reads the map | no finding on a clean game |
| SAF-3 approval before building | Opus | after SAF-2 | nothing but a person at a terminal approves |
| SAF-4 tighter limits at run time | Sonnet | any time | every pinned hash unchanged |
| SAF-5 the locked-down build, SAF-6 a review pack | Opus, Sonnet | after SAF-3 and SAF-2 | the same binary bytes where builds reproduce |

## Lanes

Packages in one lane touch the same files, so a lane runs one thread at a time, in the
order shown. Different lanes run side by side. Start a package only when its "Needs" line
is satisfied on main; a package named in brackets is what an entry waits for.

| Lane | Order | Tier |
| --- | --- | --- |
| Tick | CORE-5, TLS-3, AST-8, WLD-11, CORE-10, CORE-11 | Opus, Sonnet, Opus, Opus, Opus, Opus |
| Small core | CORE-7, CORE-8 | Sonnet |
| Scripts | SCR-7, SCR-5, SCR-6 | Opus |
| Menus | UI-6 | Sonnet |
| Kits: rules | KIT-3, KIT-5, KIT-14 (one thread); KIT-10, KIT-11 (one thread); KIT-12; KIT-13 (CORE-5); KIT-4 (CORE-7); KIT-8 and KIT-18 (INP-2); KIT-15 (AUD-5); KIT-16 (UI-5); KIT-17 (REN-8); KIT-19 (PHY-3); KIT-20 (NAV-5, CORE-10) | Sonnet |
| Kits: feel | KIT-7; KIT-6 (CORE-7); KIT-9 (KIT-6; its third-person body after ANI-2) | Opus |
| Templates | TPL-11 alone first. Then two at a time: TPL-7 (KIT-7), TPL-5 (KIT-5, KIT-10), TPL-8 (KIT-12), TPL-1 (KIT-8, KIT-10, KIT-11), TPL-4 (KIT-18), TPL-10 (KIT-12, KIT-13), TPL-3 (KIT-9, KIT-16), TPL-9 (KIT-18, UI-8), TPL-2 (KIT-4, KIT-9, ANI-2) | Sonnet; TPL-2 Opus |
| Renderer | Three chains side by side, one thread at a time in each: the lit shader (REN-10, REN-7, REN-9, REN-15, then WLD-5 after PHY-11), the post chain (REN-2, REN-4, REN-6), the sky (REN-8, REN-14, REN-16) | Opus; REN-10 Sonnet |
| Frame | FRM-7; FRM-8; FRM-4 | Sonnet, Opus, Sonnet |
| Frame cost | FRM-5, FRM-6 | Opus |
| Observe | FRM-7 (the same thread as in Frame), TLS-4, TLS-2, AI-10, PHY-6 | TLS-4 Opus; rest Sonnet |
| Screen UI | UI-8 (its themed images after TWO-2), UI-5 (CORE-5), UI-7 (CORE-7), UI-9, INP-3, TLS-6 (INP-3) | UI-8, UI-9, INP-3 Opus; rest Sonnet |
| Input | INP-2 and INP-4 side by side; INP-5; A11Y-3 | Sonnet |
| Shipping | SHP-8, SHP-3, SHP-6, SHP-9, SHP-4, NET-5 | Sonnet |
| Mods | SHP-7 (AST-15), SHP-11 | Opus |
| Checks | TLS-12; then TLS-11, NET-1's CI job, DOC-6, DOC-3 one after another (`ci.yml`, `repo_hygiene.rs`) | TLS-12 Opus; rest Sonnet |
| Nightly | TLS-16, AST-2, TLS-10 | Sonnet |
| Safety nets | TLS-8; DOC-2 | Sonnet; Opus |
| Agents | AI-11, AI-9, AI-4 | Opus, Sonnet, Opus |
| Playtests | TLS-7 | Opus |
| 2D | TWO-2, TWO-4, TWO-3, WLD-7 | Sonnet, Sonnet, Opus, Opus |
| World | WLD-2; WLD-3 (PHY-4, CORE-8); WLD-9 (WLD-11); WLD-4; WLD-13; WLD-15; WLD-16; WLD-18 (WLD-16). WLD-17 beside them (the scatter crate) | Opus |
| World cells | WLD-11 (its `sim.rs` call in the Tick lane); WLD-12; SHP-10 | Opus |
| Weather | WLD-14 (CORE-10, PHY-7, CORE-8); REN-14, then REN-16, in the sky chain of the Renderer lane | Opus |
| Hands | INP-6; then ANI-9 (ANI-4) and XR-3; INP-7 (ANI-9) | Opus |
| Animation | ANI-2; then ANI-4, ANI-3, ANI-5; ANI-8 beside them (its own files); ANI-7 (CORE-7; camera rails after WLD-2) | Opus |
| Sound | AUD-5, AUD-8, AUD-4, AUD-9, AUD-7 (CORE-5), AUD-6, A11Y-1 | AUD-8, AUD-4, AUD-9 and AUD-7 Opus; rest Sonnet |
| Assets | AST-9 beside one Sonnet chain: AST-10, AST-7, AST-6. Then AST-15, AST-5 (PHY-4), AST-3 (ANI-2), AST-12; AST-16 beside them (files of its own) | AST-9, AST-15, AST-5, AST-3, AST-12, AST-16 Opus |
| Network | NET-1, NET-6, NET-10, NET-8; then NET-9, NET-4 | Sonnet; NET-9 and NET-4 Opus |
| Physics | PHY-3; PHY-7. Fluids (decision 0719), one thread: PHY-5, then PHY-8, PHY-13, PHY-11, PHY-9, WLD-10, PHY-12 (after PHY-7), PHY-14 (wind on water, after PHY-12), PHY-10 (after WLD-3), PHY-15 (WLD-15). PHY-16 beside the fluids (the physics crate, files of its own); PHY-17 (the character step: not beside PHY-16) | Opus; PHY-7 Sonnet |
| Navigation | NAV-4, NAV-2, NAV-5 (CORE-10), NAV-6 (WLD-3) | Opus |
| Docs | DOC-4, DOC-5 | Sonnet |
| Devices | PLT-4 | Sonnet |
| Words | L10N-1 (UI-5), A11Y-2 (AI-10) | Opus, Sonnet |

Kits and templates: each is its own folder. A kit adds one block to the kit list in
`crates/engine-agent/src/kits.rs`, a template one registration line, each in
alphabetical place, and a stability mode after the most related one. That is why the two
kit lanes and two templates can run side by side. A kit that needs something the engine
lacks stops and names the package that owns it (the kits page, "Area rules").

Lanes that share a file with the editor workstream (Frame, Input, and TLS-2) check its
open pull requests before they start.

## Pending parts

Small leftovers of finished packages (ROADMAP.md, "Take a package", step 10). Hand one out
when what it waits for is on main.

| Part | Waits for | Tier |
| --- | --- | --- |
| AI-3: prefab copies (one line with a count in the orientation answers) | nothing | Sonnet |
| NAV-1: TWO-1 tiles (solid tiles block cells) | nothing: TWO-1 is on main | Opus |
| ANI-1: FBX route (the same character through the FBX converter) | nothing | Sonnet |
| INP-1: AST-10 pad glyphs (a `{bind:...}` prompt draws the pad button's picture) | AST-10 | Opus |
| UI-2: SHP-1 settings menu (the player's UI scale on a settings screen) | built by UI-6; its thread takes the part off | Sonnet |

Settled by this refresh: the first scheduled results of TLS-1 and TLS-13 (see their
records), and AUD-2's pause part (pull request 176).

## Not queued

Wave 3, and what waits for a person or a device, stays out of the lanes until a refresh
puts it in: AI-7, ANI-6, AST-4 (the owner's choice), AST-13, L10N-2, NET-2 (after TLS-12),
NET-3, NET-7, PLT-1, PLT-2, PLT-3, PLT-5, REN-11, TPL-6, TPL-12, XR-2, XR-4. SHP-7 and
XR-3 left this list in the third refresh (the Mods and Hands lanes).
NET-3 (done 2026-12-16, decision 0569) added NET-11 to NET-16 on
[network-2.md](network-2.md), in build order, for the next refresh to place in a lane; NET-11
needs nothing and may be taken now.
CORE-12 (modules that rest by name, [core.md](core.md)) and then WLD-27 (big world changes
without a hitch, [world-2.md](world-2.md)) came from the long-skip question of decision 0810;
both wait until a game asks for them, and neither goes before work already started.
WLD-28 (ground that changes far from every player, [world-2.md](world-2.md), decision 0891)
also waits for a game's ask; it shares one ground write path with WLD-27 and PHY-19.
A thread may still take one whose needs are on main when its lane above is empty.

## Owner asks to collect

See [owner.md](owner.md). Two sessions have passed five waiting packages, so one message
for the whole batch is due:

- OWN-1 (hardware GPU pass, machine time only): done 2026-12-06
  ([proofs/hardware-gpu.md](../proofs/hardware-gpu.md)); repeat next wave.
- OWN-4 (a real agent client, and a person playing, about fifteen minutes): SHP-1, SHP-2,
  AST-1, FRM-1, FRM-3, INP-1, UI-3, CORE-1.
- OWN-5 (benchmark runs with real models, spends model credits): AI-1. It is the number
  the next refresh should be steered by.
- With them: OWN-2 (listening: AUD-1, AUD-2, AUD-3) and the pad part of OWN-8 (INP-1,
  UI-4); its device report waits for PLT-4. OWN-3 (a worn headset: FRM-1) when a headset
  is at hand.
