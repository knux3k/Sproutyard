# Roadmap: kits and templates, second page: starter templates (TPL)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" in
[kits.md](kits.md) (they apply here too) and your package only. Started 2026-12-14 when
[kits.md](kits.md) had reached the size limit; the starter templates (TPL-1 on) moved here
unchanged. Decision numbers: as in kits.md, then the first free one when the work begins.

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
- Status (TPL-6): done 2026-12-14, PR 460, level usable, OWN-4 pending
- Proof (TPL-6): cloud Linux, debug, llvmpipe: `cargo test -p engine-starter` (80 seeds x 9 levels: no bend under 14 m, road clear of itself, grid on the road); `-p engine-cli --test starter` (autopilot wins 12 made games first try, 56 to 96 s; image `examples/reference/starter-racing.png`; digest moved by the thirteenth genre). Stability `starter-racing`, `-render` 3 seeds x 3,600 ticks, tick p99 4.2 to 7.7 ms (debug). Decision 0753.
- Unchecked (TPL-6): driving by hand on keys and pad (OWN-4); release tick time and 216,000 ticks; solid cars (snapshot check fails on touching cars, 0685); art for the cars; Windows hash of the example on main.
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
(waits for NET-2), battle arena with online play (waits for NET-16).
