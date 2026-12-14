# Game starter (decision 0150)

One idea to a playable, tested game. Code: `crates/engine-starter` (brief, levels,
templates in `templates/*.ts`), operations in `crates/engine-agent/src/starter.rs`.

## Use it

```bash
sproutyard make "a 3d maze where a moth collects lanterns and avoids bats"   # asks the interview first
sproutyard make "a moth maze" --answer genre=maze --answer view=3d          # answers up front (or --yes)
sproutyard make --brief my.brief.json --path games/my-game                   # your own brief
sproutyard generate run --project games/my-game                              # paid art (keys on the machine)
sproutyard make --refresh --path games/my-game                               # art in, tests re-pinned
```

## Interview (decision 0151)

Making from a prompt asks the person first. `game_interview {prompt, answers?}` returns the
open questions (`genre`, `view`, `setting`, `player`, `pickups`, `enemy`, `goal`, `style`,
`difficulty`, `length`, `title`, `extra`), each with choices or examples and the guess kept if
unanswered, plus notes for ideas no template fits. Pass the replies as `answers` (strings by id)
to `game_brief` or `game_make`. `game_make` refuses a bare prompt (`starter.interview_needed`)
unless `skip_interview` is set because the person declined. The answers land in
`interview.json`; `extra` becomes a handoff TODO and the output's `wishes`. On a terminal the
CLI asks the questions itself; elsewhere give `--answer id=value` or `--yes`.

## Operations

As operations: `game_brief {prompt}` returns a brief and its slots without writing; improve it
(title, pitch, style, one `describe` per slot, words, colors), then `game_make {path, brief}`.
Output: slots and where their art came from, `pending` recipes, the autopilot's win time and
seed, test counts, handoff status.

## Menus (decision 0717)

Every template lists the `menus` kit in `TemplateDef.kits`; a template with kits gets them
copied into `scenes/kits/<name>/` by `game_make`. For `menus` that means
`scenes/title.scene.json` (the package entry), a pause menu in `main.scene.json` (Esc or pad
Start; restart is R or pad North), `tests/title.test.json` and `tests/pause.test.json`. The
title scene is rebuilt by refresh together with `main`; change the look in
`scenes/kits/menus/theme.ts`. The wiring is `crates/engine-starter/src/menus.rs`.

## Brief (`brief.json`)

`template` `maze` | `runner` | `platformer` | `physics` | `tower` | `puzzle` | `cards` | `arena` | `rooms` | `adventure` | `village` | `story` | `racing`; `view` `2d` | `3d` (maze only); `difficulty` easy | normal |
hard; `size` small | medium | large; `seed`; `style` (added to every art prompt); `words`
{`pickups`, `win`, `lose`}; `colors` {`background`, `accent`} as `#rrggbb`; `assets.<slot>`
{`describe`, `use` (path or `pool:<id>`), `search` (lookup words)}. Slots: maze 2D player,
enemy, pickup, goal, wall, floor; maze 3D player, enemy, pickup, goal, wall (models); platformer
player, enemy, pickup, goal, spikes, ground, background; physics player, pickup, goal, plank,
spring, background; tower player (the tower), enemy, pickup (coin) (models); puzzle player, pickup (the crate) (models); cards player, enemy (the two figures) (models); arena player, enemy, pickup, wall (models); rooms pickup (the key), goal (the exit), wall (models); adventure player, pickup, goal, wall (models); story player, guide (portraits), background; racing player, enemy (cars) (models); village player, pickup, villager (sprites), wall, ground (tiles); runner as the platformer.

## Physics toy (decision 0672)

Template `physics`: a 2D side view on the engine's rigid bodies and joints. The player pushes a
ball (A/D, also in the air) down ramps, over seesaws and through flaps on hinges and off spring
pads to the goal. The map legend and the tuned numbers are in its folder's `mod.rs` and CONFIG.
No enemies: the pitch and README leave them out for a template without an `enemy` slot. Example:
`examples/starter-physics`.

## Arena shooter (decision 0679)

Template `arena`: 3D, seen from above, built from kits only (`topdown`, `weapons`, `enemies`,
`health`, `menus`). Move with one stick, aim and fire with the other or the mouse, dodge, and
survive every wave; `waves` in CONFIG lists chasers and shooters per wave, and clearing the last
wins. Enemies leave the gates (`S`) on the scene's navigation area, so they are not on the map
(`enemy_mark` `'\0'`) and there is no goal slot. Example: `examples/starter-arena`.

## Endless runner (decision 0690)

Template `runner`: 2D side view. The hero runs by itself and speeds up with the distance
(`speedStart` to `speedTop` over the first `ramp` metres); the one control is the jump of the
`platformer` kit. Gaps and spikes are sized and spaced for the speed where they stand, fliers
hang where only a needless jump meets them. The finish banner stands at the stated distance
(200, 300 or 450 m by size): passing it wins, then the stretch from `loopStart` to the banner
repeats at top speed until the lives are gone, with entities only for the columns near the
camera. "endless", "runner" or "infinite" in a prompt pick it before the platformer. Example:
`examples/starter-runner`.

## Tower defence (decision 0691)

Template `tower`: 3D, seen from above, no physics and no kit but the menus. Enemies walk the path
(`=`, from `S` to `B`) by distance; the player moves a cursor, buys `dart` or `cannon` towers on open
ground (`.`), sells, calls waves early. `plan` in CONFIG is the autopilot's stated placement (the
proof); `waves` lists grunts, runners and brutes. Example: `examples/starter-tower`.

## Grid puzzle (decision 0739)

Template `puzzle`: 3D, seen from above, no physics and no kit but the menus. Push crates (`*`) onto
targets (`t`) on a walled board, one tile a move, no pulling, Z undoes. The level is made
backwards from the solved board (random pulls) and then solved by a push search, so every level is
proven winnable; `solution` in CONFIG is its move list (`u d l r`) and `par` its length, which the
autopilot plays. Example: `examples/starter-puzzle`.

## Card game (decision 0741)

Template `cards`: a board game against the computer. Both sides hold a hand of cards with a number on
each edge; you place one card a turn, every enemy card next to it with a lower facing edge turns, and
when the board is full more cards wins (a tie is a loss). The cards are screen UI (`UiNode`, `UiRect`,
`UiText`), the table and two figures are in the world. The deal is searched: `plan` in CONFIG is a
winning line against the computer's rule (`policy`: `first` easy, `greedy` normal and hard), which the
autopilot plays. Keys: arrows or WASD, Q and E, Space. Example: `examples/starter-cards`.

## First-person rooms (decision 0742)

Template `rooms`: 3D, seen through the player's eyes, built from kits (`characters`, `interact`,
`menus`). A row of rooms (3, 4 or 5 by size) joined by locked doors; each room has a note that
says how to open its door: take the key (`k`), open the chest that holds it (`c`) or pull the
lever (`l`, no key). Easy has only keys, normal adds chests, hard adds levers. Use the exit
(`G`) in the last room to win; there is no loss. Keys: WASD or stick walk, mouse, right stick or
arrows look, E uses what the prompt names. The autopilot reads the notes and does what they say
(its walk is breadth first over the map's tiles), so every level is proven finishable; the
level's floor is checked to be one piece with the doors open. Example: `examples/starter-rooms`.

## Third-person adventure (decision 0744)

Template `adventure`: 3D, third person, built from kits only (`characters`, `locomotion`, `cameras`,
`pickups`, `mechanisms`, `menus`). A knight walks relative to the orbit camera through a tree of
rooms (one tile is two metres): keys open the locked doors of their letter, plates lower the gate
once all are pressed, a low wall in a doorway is jumped, and the goal (`G`) wins. Coins (`*`) are
optional. The player and its knight are scene entities (`player`, `player-look`), because a
model's rig and animation graph are read when a scene loads; a generated player model replaces
the knight without clips. `route` in CONFIG (keys and plates in the order the way meets their
doors, then the goal) is what the autopilot walks. Example: `examples/starter-adventure`.

## Village (decision 0748)

Template `village`: 2D, top down, on tile maps, built from the kits `dialogue`, `quests` and `menus`. A
town with a villager on the left, a field on the right with a gate in the fence: walk into the
villager to talk, take the request, pick the pickups in the field (`*`), walk into the villager
again to hand them over. The ground and the hedges are two `TileMap` entities (a tile slot's
image, or `builtin:white` tinted for a placeholder); the player walks tile by tile like the
maze's. What the villager says is the text `TALK` in `game.ts` (conditions on the game state keys
`accepted`, `herbs` and `handed`); the three quest steps are `QUEST`. The autopilot walks to the
villager, takes the first answer, gathers every pickup and talks again; the kit's `choose` plays
an answer for it. Example: `examples/starter-village`.

## Story (decision 0747)

Template `story`: 2D, a branching story read and chosen on the screen, built on the `dialogue` and
`menus` kits. The map is the story's dialogue text, one row per line (format in
`scenes/kits/dialogue/dialogue.ts`'s header). A guide and you pass three to five scenes (by size);
each offers three ways to act (kind, bold, wary) and adds one to that count. A strict majority of one
count is that ending, anything else the fourth, so there are four endings; the seed picks which of the
first three is the true one (`trueEnding` in CONFIG, the game's `won`) and, on easy and normal, the
guide hints at it. Slots: `player` and `guide` portraits (a lit speaker, the other dimmed) and a
`background`; the backdrop's colour changes with the scene. The proof reads the text back with an
interpreter of the kit's rules and finds a route to every ending: F1 plays the true one, F2 to F4 the
others (`routes` in CONFIG; the autopilot jumps to the node each route names and lets lines run on).
R plays again; the HUD counts the endings found. Example: `examples/starter-story`.

## Racing (decision 0753)

Template `racing`: 3D, a car race on a generated track, built on the `car` kit (KIT-19) and the swept
road of WLD-2. The map has one row per control point of the track: its distance from the middle in
metres (52 to 76; 8, 10 or 12 points by size), the points standing at equal angles, so the loop is
star-shaped and cannot cross itself. A closed curve through them is the `Path` of the road, a
12 m ribbon with two kerbs, and gates (`gate0` is the line) stand across it about every 22 m. Laps are 2, 3 and 3
by size; rivals are 2, 3 and 4. A rival is the kit's driver (`bot`) at a top speed set by the
difficulty (14 to 21 m/s; the autopilot is 22), so the autopilot (F1, the same driver) is the
proof. Cars pass through one another (layers; decision 0753). A countdown of three seconds holds every car; the first car to finish the laps decides the
race (`won` if it is yours, `lost` if not); R races again. Slots: `player` and `enemy` cars
(models; paint for the shape placeholders). Example: `examples/starter-racing`.

## A made game

`brief.json`, `scenes/scripts/game.ts` (only its CONFIG block is rewritten), `build.ops.json`
(+ your `custom.ops.json`), `scenes/main.actions.json` (F1 autopilot, R restart),
`assets/generated/*.recipe.json`, `tests/autoplay.test.json` and `tests/idle.test.json`,
README.md, providers.json (Qwen images, Tripo models), handoff files.

Refresh never changes code outside the CONFIG block, so a game keeps the template version it was
made with. To take a newer template, delete `scenes/scripts/game.ts` (your edits in it go too)
and refresh.

## Proofs

In [proofs/games.md](proofs/games.md#game-starter-decision-0150).
