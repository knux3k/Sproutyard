# Roadmap: kits and starter templates (KIT, TPL)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. The framework is AI-5 (kits) and AI-6 (templates) in
[ai-first.md](ai-first.md); nothing here starts before those. Decision numbers: none set
aside; when a kit makes a real choice, take the lowest number of the AI spare (0670 to
0679) that no "Decisions" line lists yet, and add a `- Decisions: NNNN.` line under your
entry.

Each entry below is a package of its own, written short because the framework fixes the
shape. Two kits come from other pages: menus (UI-6) and the locomotion graph (ANI-2).

## Area rules

- An agent must be able to use a kit after reading under 1.5 KB: the purpose line, the
  parameters and one example in `kit.json`. If it needs more, the kit is too clever.
- A kit never changes the engine. When a kit needs something the engine lacks, stop, write
  the gap under the kit as an open question and name the package that owns it.
- State lives in components and script state, so saves, replays and hashes work. No hidden
  state at module level.
- Every kit has: a scenario test that passes in a new project, a stability mode in the
  engine's suite, a reference image if it draws, and the cost of 100 users recorded.
- Kits talk through named messages and events listed in `kit.json`. A kit names the kits
  it works with; it does not reach into their files.
- Feel is tuned, then stated as numbers (jump: apex after 0.35 s at 2.5 units). The
  defaults are the tuned values; every one is a parameter.
- Art and sound come from the pool or from recipes with provenance. Plain shapes are fine.
- A template makes a whole game: at most six interview questions, a seeded level, a proof
  that the level can be won (an autopilot or a TLS-7 playtest), tests and a stability suite
  written into the game, one reference image. Its games raise no warnings in
  `project_validate`.
- Tier is Sonnet unless the entry says Opus (feel that needs judgement).

## Kits

### KIT-1 Health, damage and death
- Status (KIT-1): done 2026-12-02, PR 159, level usable
- Proof (KIT-1): `kits/health/tests/kit-health.test.json`: a box on a hazard is hit at ticks
  35, 65 and 95 and dies at tick 95, hash pinned; `kit-health-bar.test.json`: bar at a third,
  reference image; stability mode `kit-health`; 100 users 1.4 ms p50 a tick (`kit.json`).
- Size: S. Wave: 1. Built by the AI-5 thread as part of AI-5; not taken alone.
Hit points, damage with a short safe time after a hit, healing, a death event and an
optional health bar. Done when: a hazard kills a test character at a pinned tick.

### KIT-2 Pickups, inventory and keys
- Status (KIT-2): done 2026-12-02, PR 159, level usable
- Proof (KIT-2): `kits/pickups/tests/kit-pickups.test.json`: two coins and a key taken, the
  key opens a locked door at tick 63, HUD `Coins 2`, reference image, hash pinned; save at tick
  70 and load keep the count and the hash (`--test kits`); stability mode `kit-pickups`.
- Size: S. Wave: 1. Built by the AI-5 thread as part of AI-5; not taken alone.
Things to collect, a counted inventory in script state, items that unlock something, a HUD
count. Done when: collect, save, load and the count is the same.

### KIT-3 Checkpoints and respawn
- Status (KIT-3): done 2026-12-06, PR 246, level usable
- Proof (KIT-3): `kits/checkpoints/tests/kit-checkpoints.test.json`: a runner touches two
  checkpoints, falls out of the world twice and is back at the second one, 190 ticks, hash
  pinned, reference image; `--test kits` (new project gets the kit, test passes); stability
  mode `kit-checkpoints`; 100 runners 1.4 ms p50 a tick (`kit.json`). Cloud Linux; the image
  drew on a software Vulkan adapter. Decision 0671.
- Unchecked (KIT-3): the health kit's `revive` after `respawned` (documented, not in a test).
- Decisions: 0671.
- Size: S. Wave: 2. Needs: AI-5, KIT-1.
Touch a checkpoint, die, come back there with stated things reset. Done when: a pinned
replay dies twice and ends at the second checkpoint.

### KIT-4 Doors, switches, triggers and moving platforms
- Status (KIT-4): done 2026-12-10, PR 343, level usable, OWN-4 pending
- Proof (KIT-4): `kits/mechanisms/tests/kit-mechanisms.test.json`: three plates pressed on ticks 28, 60, 90 open the door only on tick 90 (arrives 209); a button lifts a lift 3 m with a character on it (no `slipped`, grounded on it), a patrol platform; `-two`: only two plates, door never starts; `-look` image 640x360; hash pinned; `--test kits`; stability mode `kit-mechanisms`; 100 patrol platforms + 100 plates 2.3 ms p50 (`kit.json`). Cloud Linux, llvmpipe. Decision 0736.
- Unchecked (KIT-4): a person on a lift with a pad (OWN-4); Windows hashes (CI); a platform turning (the kit moves, not turns).
- Size: S. Wave: 2. Needs: AI-5, PHY-1 (riding platforms), CORE-7 (curves).
Switches and pressure plates that send a message; doors, lifts and platforms that listen;
"all of these" and "any of these" combiners. Done when: a three-switch door opens only
with all three, and a character rides a lift without sliding.

### KIT-5 Spawners, waves and pools
- Status (KIT-5): done 2026-12-06, PR 247, level usable
- Proof (KIT-5): `kits/spawners/tests/kit-spawners.test.json`: 10,000 spawns over 10,005
  ticks make at most 21 entity ids (`high_id` under 30, hash pinned), three unpooled waves
  of three, reference image; `--test kits`; stability mode `kit-spawners`; 100 spawners
  8.8 ms p50 a tick at one spawn and release each a tick (`kit.json`). Cloud Linux. Decision 0673.
- Unchecked (KIT-5): heap growth over the long stability length (CI's nightly soak); a
  prefab with children in the pool (rules say the switch-off covers them, no test).
- Decisions: 0673.
- Size: S. Wave: 2. Needs: AI-5, CORE-2 (inactive entities), CORE-4.
Spawn a prefab on a timer, in waves or on a message, with a cap; reuse entities instead of
making new ones. Done when: 10,000 spawns over a long run grow neither memory nor ids.

### KIT-6 Cameras
- Status (KIT-6): done 2026-12-10, PR 324, level usable, OWN-4 pending
- Proof (KIT-6): `kits/cameras/tests/kit-cameras-{follow,side,top,orbit,first,cuts}.test.json`: one reference image per mode, camera place to 2 mm, cuts on ticks 120 and 180, hash pinned; `--test kits`: `camera_paths_are_pinned` (every camera every 30 ticks to 1.5 mm), `cameras_do_not_judder_at_144_frames_over_60_ticks`, `a_hard_cut_is_drawn_at_once`; stability mode `kit-cameras`; 100 cameras 5.7 ms p50 (`kit.json`). Cloud Linux, 4 cores; images on llvmpipe. Decision 0731.
- Unchecked (KIT-6): watched in a real window at high refresh, felt with a pad and mouse (OWN-4); Windows hashes (CI).
- Tier: Opus. Size: M. Wave: 2. Needs: AI-5, FRM-1 (smooth motion), CORE-7.
Follow with dead zone and look-ahead, side-scroll with room limits, top-down, orbit with
collision so walls do not hide the player, first person, shake and short cuts between
them. Done when: each has a reference image and a pinned path; no jitter at 144 frames a
second with 60 ticks (FRM-1's test).

### KIT-7 Platformer movement
- Status (KIT-7): done 2026-12-06, PR 239, level usable
- Proof (KIT-7): `kits/platformer/tests/`: one pinned replay per rule (run, jump held and tapped, coyote and late, buffer and late, wall slide with image, wall jump, dash), hashes pinned; stability mode `kit-platformer`; 100 characters 5.6 ms p50 (`kit.json`). Template: 18 levels (3 sizes, 3 difficulties, 2 seeds) give the same autopilot result and path, compared every 30 ticks. Cloud Linux, 4 cores.
- Unchecked (KIT-7): played by hand with keys or a pad; Windows hashes (CI); riding moving platforms; slopes over 45 degrees read as walls.
- Tier: Opus. Size: S. Wave: 2. Needs: AI-5, PHY-1, PHY-2.
- Decisions: 0675.
Run with acceleration, variable jump height, a short grace after leaving a ledge, a jump
pressed slightly early still counts, wall slide and wall jump, dash. Done when: each rule
has a pinned replay, and the platformer template uses the kit with unchanged level proofs.

### KIT-8 Top-down and twin-stick movement
- Status (KIT-8): done 2026-12-09, PR 296, level usable, OWN-4 pending
- Proof (KIT-8): `kits/topdown/tests/kit-topdown-pad.test.json` (sticks, pad dodge) and `kit-topdown-pointer.test.json` (keys, pointer aim, reference image) end within 1 mm (0.2 mm apart), hashes pinned; `kit-topdown-eight.test.json`: eight-way snaps a 0.9/0.3 stick to +X (z stays -4.000), cooldown refuses a second dodge, a wall stops one; `--test kits`; stability mode `kit-topdown`; 100 characters 2.9 ms p50 (`kit.json`). Cloud Linux, 4 cores; image on llvmpipe.
- Unchecked (KIT-8): feel with a real pad and mouse (OWN-4); Windows hashes (CI). Decision 0678.
- Decisions: 0678.
- Size: S. Wave: 2. Needs: AI-5, INP-2 (aim at the pointer).
Eight-way or free movement, aim with stick or pointer, dodge. Done when: pinned replays
for pad and for pointer aim end at the same place.

### KIT-9 First-person and third-person characters
- Status (KIT-9): done 2026-12-11, PR 356, level usable, OWN-4 pending, reference image pending
- Proof (KIT-9): `kits/characters/tests/kit-characters{,-crouch,-blocked}.test.json`: first and third person over stairs, slope, a 1.5 m gap (jump 104, land 151), crouch under a 1.3 m gap held until the head fits (stands 376, physics refuses from 332, PHY-17), interact ray, hashes pinned; `--test kits` knight with orbit camera; stability mode `kit-characters`; 100 characters 17 ms p50. Cloud Linux, 4 cores.
- Unchecked (KIT-9): felt with pad and mouse (OWN-4); no image (no GPU adapter); Windows hashes (CI). Decision 0686.
- Tier: Opus. Size: M. Wave: 2. Needs: AI-5, PHY-1, FRM-1, KIT-6; ANI-2 for the third-person body.
- Decisions: 0686.
Walk, run, crouch, jump, look with mouse and stick, steps and slopes, interact ray. Done
when: both run a test course (stairs, slope, gap, low gap) with pinned replays.

**Open question (KIT-9), answered 2026-12-11 by the project owner: physics rebuilds it.** A
script cannot change a character's collider: physics builds the controller's shape once and
builds it again only after a live edit. The kit therefore keeps the crouched capsule as the
body and holds the standing head out of the world with its own shape casts (decision 0686), so
a ray or trigger above the crouch height misses a standing character, and a lift or a step up
under a low ceiling is not guarded. No package owns the gap; it belongs to the physics area.
Choices: physics rebuilds a character's shape when its `Collider` changes, a standing height on
`CharacterOptions`' side as a new optional component, or leave it. The owner chose the first:
physics rebuilds a character's shape when its `Collider` changes. PHY-17 built
it ([physics-nav.md](physics-nav.md)) and the kit now uses it.

### KIT-10 Enemies
- Status (KIT-10): done 2026-12-09, PR 282, level usable
- Proof (KIT-10): `kits/enemies/tests/kit-enemies.test.json`: four enemies, one per behaviour (patrol, chase with touch, shoot 14 shots, flee at a third of hit points, give up and return), hash pinned, reference image; `kit-enemies-crowd.test.json`: 200 enemies, hash pinned; `--test kits`; stability mode `kit-enemies`; 200 enemies 8 ms a tick mean (`kit.json`). Cloud Linux, 4 cores.
- Unchecked (KIT-10): played by hand; Windows hashes (CI); 200 enemies cost most in the engine's per-turn script state handling, not in the kit; weapons are KIT-11. Decision 0676.
- Decisions: 0676.
- Size: M. Wave: 2. Needs: AI-5, NAV-1, KIT-1.
A small state machine helper and ready behaviours: patrol points, see and chase, keep
distance and shoot, flee when hurt, give up and return. Sight uses the ray hook. Done
when: each behaviour has a pinned scenario, and 200 enemies meet a stated tick budget.

### KIT-11 Weapons
- Status (KIT-11): done 2026-12-09, PR 289, level usable
- Proof (KIT-11): `kits/weapons/tests/kit-weapons.test.json`: 150 m/s shots stop at a 4 cm wall (ticks 12, 32, 52; the box behind takes none), magazine hits on ticks 26 to 146, empty at 55 and 145, reloads at 85 and 195, ray on the fire key hits on 20 and 50, a melee swing hits on 36 and knocks a box 1 m, hash pinned, reference image; `kit-weapons-crowd.test.json`: 100 turrets, 800 impacts, hash pinned; `--test kits`; stability modes `kit-weapons`, `kit-weapons-crowd`. Cloud Linux, 4 cores; image on a software Vulkan adapter.
- Unchecked (KIT-11): played by hand; heard (OWN-2); Windows hashes (CI). Decision 0677.
- Decisions: 0677.
- Size: M. Wave: 2. Needs: AI-5, KIT-1, SCR-1 (shape queries), AUD-3 for sounds.
Projectiles (pooled), instant-hit rays, melee swings as timed shape queries, ammunition and
reload, knock-back. Done when: fast projectiles do not pass through thin walls in a test,
and damage arrives on pinned ticks.

### KIT-12 Dialogue and choices
- Status (KIT-12): done 2026-12-11, PR 355, level usable, translated lines pending, OWN-4 pending
- Proof (KIT-12): `kits/dialogue/tests/kit-dialogue*.test.json`: the guard example reaches `pay`, `joke` and `left` by recorded pad, keys and pointer, hashes pinned, 640x360 image of the choices; `--test kits` `a_dialogue_file_with_a_broken_link_is_refused_with_its_file_and_line` and `a_conversation_saved_at_its_choices_goes_on_the_same_after_a_load`; stability mode `kit-dialogue` (3 seeds, 30000 ticks); 100 boxes 9 ms a tick, debug build (`kit.json`). Cloud Linux, lavapipe. Decision 0694.
- Unchecked (KIT-12): a real window, mouse and pad; long lines and choice texts (choices do not wrap); the cost in a release build; Windows hashes (CI).
- Decisions: 0694.
- Size: M. Wave: 2. Needs: AI-5, UI-3, UI-4; L10N-1 for translated lines.
A dialogue file (lines, speakers, choices, conditions on game state, effects), a text box
that types out and can be skipped, a choice list driven by pad or pointer. Done when: a
branching example reaches each ending by recorded input; a broken link in a file is
refused with the file and line.

### KIT-13 Objectives and quests
- Status (KIT-13): done 2026-12-10, PR 336, level usable, OWN-4 pending
- Proof (KIT-13): `kits/quests/tests/kit-quests.test.json`: an ordered three-step quest (3 herbs) and an unordered two-step one, early progress ignored, `quest.done` on tick 111, hash pinned; `-mid` test: tracker text and 640x360 image; `--test kits` `a_quest_saved_in_the_middle_finishes_the_same_after_a_load` (save at tick 65, same state, same hash 80 ticks on); stability mode `kit-quests`; 100 logs + trackers 1.5 ms p50 (`kit.json`). Cloud Linux, llvmpipe. Decision 0735.
- Unchecked (KIT-13): the tracker in a real window and with long titles (no wrapping); Windows hashes (CI).
- Size: S. Wave: 2. Needs: AI-5, CORE-5 (game state across scenes).
Objectives with steps, counters and order, shown in a small tracker, saved with the game.
Done when: a three-step quest completes by replay and survives a save in the middle.

### KIT-14 Score, timer, lives and HUD
- Status (KIT-14): done 2026-12-06, PR 251, level usable
- Proof (KIT-14): `kits/scoreboard/tests/kit-scoreboard*.test.json`: score 15 and a life
  lost at pinned ticks, a 3 s count-down across a 30 tick pause ends at tick 209, HUD texts
  `Score 15`, `Time 0:00`, `Lives 1`, hash pinned; the HUD reference image at 320x180,
  640x360 and 960x540; `--test kits`; stability mode `kit-scoreboard`; 100 boards 5.4 ms p50
  (`kit.json`). Cloud Linux, software Vulkan. Decision 0674.
- Unchecked (KIT-14): a real window at other aspect ratios than 16:9; the long stability length.
- Decisions: 0674.
- Size: S. Wave: 2. Needs: AI-5, UI-2.
Counters with events at limits, a count-down or count-up timer that respects pause
(CORE-1), a HUD that fits any window. Done when: a HUD reference image at three sizes.

### KIT-15 Effects pack
- Status (KIT-15): done 2026-12-11, PR 369, level usable
- Proof (KIT-15): `kits/effects/tests/kit-effects.test.json`: six prefabs spawned, `effect.played` and each one's sound on ticks 11, 41, 45, 47, 49, 57, none clipped, hash pinned, contact sheet `kit-effects.png` (tick 60, 640x360); `-gone` test: all removed by tick 240; `-crowd` test: 100 kept effects, 2,000 plays, old bursts dropped, hash pinned; `--test kits`; stability modes `kit-effects`, `kit-effects-crowd`; 100 effects 4.3 ms p50, debug build (`kit.json`). Cloud Linux, 4 cores, lavapipe. Decision 0692.
- Unchecked (KIT-15): seen in a real window and heard (OWN-2); Windows hashes (CI); drawing cost of 100 effects. REN-13's effect prefabs: fire, rain, snow and heal are not built.
- Decisions: 0692.
- Size: S. Wave: 2. Needs: AI-5, AUD-5 (made sounds); REN-13 optional.
Hit flash, dust, sparks, smoke, explosion, pickup sparkle, each one prefab with its sound.
Done when: a contact sheet of all effects is the reference image.

### KIT-16 Interact prompts and world labels
- Status (KIT-16): done 2026-12-11, PR 371, level usable, OWN-4 pending, pad button pictures pending
- Proof (KIT-16): `kits/interact/tests/kit-interact.test.json`: a walk past a chest, lever and door, 4 uses, prompt and highlight on the lever at tick 360, hash pinned; `-far`: nothing in reach or used; `--test kits` `rebinding_changes_the_interact_prompt`: "Press E to pull", after `input_rebind` "Press F to pull", same hash, two reference images; stability mode `kit-interact`; 100 players by 100 things 5.5 ms p50 (`kit.json`). Cloud Linux, 4 cores, lavapipe. Decision 0693.
- Unchecked (KIT-16): a real window and pad (OWN-4); pad pictures wait for AST-10 (text "X" now); `test_run` images show the raw token; the mechanisms switch as a lever checked once by hand; Windows hashes (CI).
- Decisions: 0693.
- Size: S. Wave: 2. Needs: AI-5, UI-5 (binding tokens), INP-1.
"Press the bound key to open" shown near what can be used, with the right key or button
picture; highlight of the nearest usable thing. Done when: rebinding changes the prompt.

### KIT-17 Day and night
- Status (KIT-17): done 2026-12-11, PR 368, level usable
- Proof (KIT-17): `kits/daynight/tests`: images at 06:30, 12:00, 17:30, 22:00 (lamp lit at night); a 1500-tick day passes dawn, noon, dusk and night once each and counts day 1 (hash pinned); jump scene (`set_hour` makes no events for skipped hours); `--test kits` `the_clock_saved_in_the_night_runs_the_same_day_after_a_load`; stability `kit-daynight`, `-jump`, `-crowd`; 100 lamps and a clock 1.0 ms p50 a tick (`kit.json`). Cloud Linux, llvmpipe.
- Unchecked (KIT-17): a real desktop GPU look (OWN-4); Windows hashes (CI). Decision 0704.
- Decisions: 0704.
- Size: S. Wave: 2. Needs: AI-5, REN-8.
A clock in game state that drives sun, sky and light colour, with events at set hours.
Done when: reference images at four hours; the clock survives a save.

### KIT-18 Grid games: boards, turns and selection
- Status (KIT-18): done 2026-12-10, PR 329, level usable, OWN-4 pending
- Proof (KIT-18): `kits/grid/tests`: `kit-grid.test.json` plays a recorded 13-move Breakthrough match by keys to a win on tick 279 (hash pinned; the same match played by an independent Python copy of the rules ends on the same 16 empty cells); `--test kits` `grid_undo_returns_the_hash_of_each_earlier_position`: after each of the 13 moves, undoing back gives the hash of a run that stopped there (14 distinct hashes); pointer test picks and moves by the mouse; reference image of a picked piece; stability modes `kit-grid`, `kit-grid-crowd`; 100 idle boards 3.3 ms p50 (`kit.json`). Cloud Linux, 4 cores; image on llvmpipe.
- Unchecked (KIT-18): played by hand with mouse and pad (OWN-4); Windows hashes (CI); only a game with other rules tests the `Rules` shape (extra turns are not expressible). Decision 0684.
- Decisions: 0684.
- Size: M. Wave: 2. Needs: AI-5, INP-2.
A board of cells with pieces, turn order, legal-move highlighting, select and move by
pointer or pad, undo. Done when: a small two-side game plays a recorded match to a pinned
end and undo returns each earlier hash.

### KIT-19 Arcade car
- Status (KIT-19): done 2026-12-11, PR 366, level usable, OWN-4 pending
- Proof (KIT-19): `kits/car/tests`: `kit-car-lap` (bot driver, 3 laps of an oval of 10 gates, finish at 2,106 ticks, pinned within 2,090 to 2,120, hash pinned); `kit-car-drift` (handbrake with full lock: 80 ticks of drift, 14 degrees of slip, grip restored); `kit-car-grip` (same turn without the handbrake: no drift); `kit-car` draws the chase view (llvmpipe). Stability `kit-car`, `kit-car-bot`, `kit-car-crowd` (50 cars) release, 3 seeds of 3,600 ticks; 100 cars 6.4 ms p50 once (`kit.json`). Cloud Linux, 4 cores. Decision 0685.
- Unchecked (KIT-19): feel by hand on keys and a pad (OWN-4); the lap is the bot's, no lap by a person's keys is recorded; Windows hashes (CI); open question: 100 cars, or 20 with their own `CollisionLayers`, fail the snapshot hash check (0685).
- Decisions: 0685.
- Size: S. Wave: 2. Needs: AI-5, PHY-3.
One tuned car with drift, a chase camera and lap timing along a path. Done when: a
recorded lap ends within a pinned time.

### KIT-20 Workers: needs, jobs and hauling
- Status (KIT-20): done 2026-12-11, PR 416, level usable
- Proof (KIT-20): `kits/workers/tests`: `kit-workers` (10 workers haul 100 units round a wall, rest runs down, 29 trips to the mess and 24 back, done at tick 3,734, hash pinned); `-out` (row taken out at tick 300, put back at 600, job, load and need unchanged); `-crowd` (2,000 workers empty a store round a wall, done at tick 2,398, hash pinned); `--test kits`; `engine-nav --test crowd` one_row test. Stability `kit-workers`, `kit-workers-crowd` p99 5.8 ms over 600 ticks, 3.4 ms over 12,000 (budget 10), release, 4-core cloud CPU. Decision 0703.
- Unchecked (KIT-20): drawing the workers (no `CrowdDraw` in the scenes) and a reference image; Windows hashes (CI); feel and balance of needs by hand (OWN-4); long (216,000 tick) soak; a worker removed with a load leaks that load. Adds `engine.crowdGoalRow` and `engine.crowdSetData` to NAV-5 (0703).
- Decisions: 0703.
- Size: M. Wave: 2. Needs: AI-5, NAV-5, CORE-10; KIT-10 for its state helper.
For games with many small workers, as crowd rows (NAV-5) and not entities. Each worker has
needs the game names that run down (food, rest); game code posts work at places on a job
board (fetch, carry, build, tend) with a priority; a matcher gives the nearest free worker a
job and a goal. Hauling between two stores is the job that comes built in. Matching runs as
a slow system (CORE-10), in slices. A worker taken out as an entity keeps its job and its
needs. Done when: 2,000 workers empty one store into another round a wall in a pinned number
of ticks, hash pinned; a worker whose need runs out leaves its job and comes back to it;
2,000 workers meet a stated tick budget.

## Starter templates

### TPL-1 Twin-stick arena shooter
- Status (TPL-1): done 2026-12-09, PR 298, level usable, OWN-4 pending
- Proof (TPL-1): cloud Linux, debug: `cargo test -p engine-starter` (arenas: same seed same map, walled, mirrored, all floor reachable, waves grow); `-p engine-cli --test starter` (made from a prompt, autopilot wins, 4 tests pass; digest moved only by the fourth genre; flow 381 sent, 6,840 read); test 10 draws `examples/reference/starter-arena.png` (llvmpipe). Autopilot won 37 of 37 sampled arenas (every size and difficulty) on the first seed. Release stability: `starter-arena` 3,600 ticks on seeds 1 to 4 and 7, tick p99 1.1 to 1.5 ms (budget 2.0), memory +1 to +1.4 MiB; `starter-arena-render` passes in debug. Decision 0679.
- Unchecked (TPL-1): feel on a real pad, mouse and keyboard by a person (OWN-4); frame budget on a hardware GPU; long (216,000 tick) stability run and the Windows hash of the example on main.
- Size: M. Wave: 2. Needs: AI-6, KIT-1, KIT-5, KIT-8, KIT-10, KIT-11.
- Decisions: 0679.
Waves of enemies in a generated arena; won by surviving the last wave.

### TPL-2 Third-person adventure
- Status (TPL-2): done 2026-12-12, PR 406, level usable, OWN-4 pending
- Proof (TPL-2): cloud Linux, debug: `cargo test -p engine-starter` (531 levels: a key per door, the route wins, the goal shut behind blocked doors); `-p engine-cli --test starter` (made from a prompt, autopilot wins, 4 tests pass; digest moved only by the tenth genre); test 16 draws `examples/reference/starter-adventure.png` (llvmpipe). Autopilot won 34 of 34 sampled levels (every size and difficulty), first seed. Debug stability `starter-adventure`, `-render` pass. Decision 0744.
- Unchecked (TPL-2): feel with a real pad, mouse and keys by a person (OWN-4); release tick time and frame budget on a hardware GPU; long (216,000 tick) run and the Windows hash of the example on main; a generated player has no clips.
- Tier: Opus. Size: M. Wave: 2. Needs: AI-6, KIT-2, KIT-4, KIT-9, ANI-2.
A small 3D level with keys, doors and a goal; the proof walks it.

### TPL-3 First-person explorer
- Status (TPL-3): done 2026-12-12, PR 403, level usable, OWN-4 pending
- Proof (TPL-3): cloud Linux, debug, llvmpipe: `cargo test -p engine-starter` (540 levels walled, floor in one piece, one way to each door); `-p engine-cli --test starter` (autopilot wins; example: 4 notes, 3 unlocks, 12 s; test 15 draws `examples/reference/starter-rooms.png`); stability `starter-rooms` and `-render`, 6 seeds, memory +0.3 MiB. Decision 0742.
- Unchecked (TPL-3): feel by a person (OWN-4); release tick time (debug p99 3.1 to 4.1 ms, budget 2.0) and a hardware GPU; 216,000 tick run; Windows hash; open for KIT-16: its prompt follows a destroyed thing (the template works round it).
- Size: M. Wave: 2. Needs: AI-6, KIT-9, KIT-16.
Rooms to walk through, things to read and use, one puzzle chain.

### TPL-4 Grid puzzle
- Status (TPL-4): done 2026-12-11, PR 376, level usable, OWN-4 pending
- Proof (TPL-4): cloud Linux, debug: `cargo test -p engine-starter` (levels: same seed same level, every size and difficulty solved by the search and the moves replayed to a win, harder takes more pushes); `-p engine-cli --test starter` (made from a prompt, autopilot wins, 4 tests pass; digest moved only by the sixth genre; flow read under budget); test 12 draws `examples/reference/starter-puzzle.png` (llvmpipe). Example autopilot wins in 4.6 s (47 moves). Decision 0739.
- Unchecked (TPL-4): feel with a real pad and keys by a person (OWN-4); no pointer moves; long (216,000 tick) stability run and the Windows hash of the example on main; KIT-18's grid kit is not used (decision 0739).
- Size: S. Wave: 2. Needs: AI-6, KIT-18.
Push blocks onto targets; a solver proves each generated level and gives its move count.

### TPL-5 Tower defence
- Status (TPL-5): done 2026-12-11, PR 358, level usable, OWN-4 pending
- Proof (TPL-5): cloud Linux: `cargo test -p engine-starter` (maps: one gate, one base, one unbroken path, room to build, same seed same map; the stated placement on open ground); `-p engine-cli --test starter` (made from a prompt, autopilot wins, 4 tests pass; digest moved only by the fifth genre; flow 429 sent, 5,948 read); test 11 draws `examples/reference/starter-tower.png` (llvmpipe). Autopilot won 15 of 15 levels (every size and difficulty, hard on seeds 1 to 3); nobody playing loses. Release stability: `starter-tower` 3,600 ticks seeds 1 to 3, tick p99 0.64 to 0.93 ms (budget 2.0), memory +0.2 MiB; `starter-tower-render` passes. Decision 0691.
- Unchecked (TPL-5): feel with a real pad, keys and the cursor repeat by a person (OWN-4); frame budget on a hardware GPU; long (216,000 tick) run and the Windows hash of the example on main; no pointer placement.
- Size: M. Wave: 2. Needs: AI-6, NAV-1, KIT-5, KIT-10.
- Decisions: 0691.
Enemies follow paths, towers are bought and placed; the proof is a stated placement.

### TPL-6 Racing
- Status (TPL-6): open
- Size: M. Wave: 3. Needs: AI-6, PHY-3, WLD-2, KIT-19.
A generated track from a path, laps, rivals that follow the racing line.

### TPL-7 Endless runner
- Status (TPL-7): done 2026-12-11, PR 357, level usable, OWN-4 pending
- Proof (TPL-7): cloud Linux, debug, software Vulkan: `cargo test -p engine-starter` (351 levels: every gap and spike row can be jumped at its speed, fliers clear of needed jumps, banner at the stated distance); `-p engine-cli --test starter` (a runner the autopilot wins, digest `217e8f11291ee0ae`, `examples/reference/starter-runner.png`); stability `starter-runner` 108,000 ticks, no memory growth. Decision 0690.
- Unchecked (TPL-7): feel on a real pad and keyboard by a person (OWN-4); tick time in a release build and frame budget on a hardware GPU; Windows hash of the example on main; runs of many hours (32-bit positions).
- Size: S. Wave: 2. Needs: AI-6, KIT-7.
- Decisions: 0690.
Seeded obstacles at rising speed; the proof reaches a stated distance.

### TPL-8 Story game
- Status (TPL-8): done 2026-12-13, PR 438, level usable, OWN-4 pending
- Proof (TPL-8): cloud Linux, debug, llvmpipe: `cargo test -p engine-starter` (351 stories: each reads, each of the 4 endings has a route); `-p engine-cli --test starter` (every_autopilot_key_plays_to_its_own_ending: F1 wins, F2 to F4 reach the other endings, at 3 sizes; image `examples/reference/starter-story.png`; digest moved by the eleventh genre). Stability `starter-story` 3 seeds x 20,000 ticks p99 3.0 ms (debug), `-render` 300 ticks. Decision 0747.
- Unchecked (TPL-8): reading and choosing by a person with keys, pad and mouse (OWN-4); art for the portraits; release stability and 216,000 tick run; Windows hash of the example on main.
- Size: S. Wave: 2. Needs: AI-6, KIT-12.
Scenes, portraits and branching dialogue; the proof reaches every ending.

### TPL-9 Card or board game
- Status (TPL-9): done 2026-12-11, PR 416, level usable, OWN-4 pending
- Proof (TPL-9): cloud Linux, debug: `cargo test -p engine-starter` (27 deals: same seed same deal, each searched line replayed by the Rust rules to a win); `-p engine-cli --test starter` (made from a prompt, autopilot wins, 4 tests pass; digest moved by the eighth genre); test 14 draws `examples/reference/starter-cards.png` (llvmpipe). Release stability `starter-cards` and `-render`, 3 seeds of 3,600 ticks, tick p99 0.58 to 1.19 ms, memory +0.2 MiB. Decision 0741.
- Unchecked (TPL-9): play by hand with keys and a pad (OWN-4); no pointer picking; frame budget on a hardware GPU; 216,000 tick run and Windows hash of the example on main; KIT-18 and UI-8 widgets not used (0741).
- Size: M. Wave: 2. Needs: AI-6, KIT-18, UI-8.
A turn-based game with a hand, a board and a simple computer opponent.

### TPL-10 Tile-map role-playing game
- Status (TPL-10): done 2026-12-13, PR 435, level usable, OWN-4 pending
- Proof (TPL-10): cloud Linux, debug: `cargo test -p engine-starter` (540 levels: one floor, villager reachable); `-p engine-cli --test starter` (autopilot wins, first seed; `examples/starter-village/tests`: by hand, and 2 talks and 3 quest steps by autopilot, hashes pinned; test 17 draws `examples/reference/starter-village.png`, llvmpipe). Stability 3 seeds of 20,000 ticks, p99 2.9 ms. Decision 0748.
- Unchecked (TPL-10): feel on a real keyboard and pad (OWN-4); generated tile images (256 px assumed); 216,000-tick run; Windows hash.
- Size: M. Wave: 2. Needs: AI-6, TWO-1, KIT-2, KIT-12, KIT-13.
A top-down town and field on tile maps, talk, fetch and return.

### TPL-11 Physics toy
- Status (TPL-11): done 2026-12-06, PR 244, level usable
- Proof (TPL-11): cloud Linux, debug: `cargo test -p engine-starter` (courses: each piece, start, goal); `-p engine-cli --test starter` (made from a prompt, autopilot wins, 4 tests pass; digest moved only by the third genre; flow 381 sent, 6,268 read); test 9 draws `examples/reference/starter-physics.png` (llvmpipe). Autopilot won 56 of 56 sampled courses on the first seed. Release stability: `starter-physics` 216,000 ticks, tick p99 0.74 ms, no memory growth; `starter-physics-render` passes. Decision 0672.
- Unchecked (TPL-11): feel on a real pad and keyboard by a person (OWN-4); frame budget on a hardware GPU; Windows hash of the example on main.
- Size: S. Wave: 2. Needs: AI-6.
- Decisions: 0672.
Roll a ball through a generated course of ramps, hinges and springs to a goal.

### TPL-12 VR room
- Status (TPL-12): open
- Size: M. Wave: 3. Needs: AI-6, XR-3.
Grab, throw and press in one room; proven on the simulated headset, worn check listed for
an owner session.

**Later, not planned now.** Survival crafting, city builder, rhythm game, fighting game
(waits for NET-2), battle arena with online play (waits for NET-3).
