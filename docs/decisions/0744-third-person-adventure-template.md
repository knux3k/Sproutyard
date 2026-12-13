# 0744: The third-person adventure template

Date: 2026-12-12. Status: accepted (package TPL-2). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The kits area's spare (0670 to 0679) is used up, so the
number is a free one after the roadmap's blocks.

## Context

TPL-2 asks for a small 3D level with keys, doors and a goal, whose proof walks it, built on
the kits for pickups (KIT-2), mechanisms (KIT-4), first- and third-person characters (KIT-9)
and the locomotion graph (ANI-2).

## Options

1. A template with its own movement and door logic in its script, like the grid puzzle.
2. A template that is only kits: the character, its animation, the camera, the keys and locks,
   the plates and the gate are the kits' scripts, and the template's script builds the level,
   watches for the goal and drives the autopilot.

## Decision

Option 2. The template is `adventure` (`crates/engine-starter/src/templates/adventure/`), 3D,
third person, kits `menus`, `characters`, `locomotion`, `cameras`, `pickups`, `mechanisms`.

- The level is a grid of rooms (3x2, 3x3 or 4x3 by size), three by three tiles each, one tile two
  metres, walls 2.2 m. A random spanning tree of the rooms gives the doorways, so there is one
  way to the goal, which is the room deepest from the start. On that way, `locks + 1` doorways
  are blocked (easy 1, normal 2, hard 3 locks, fewer when the way is short): one is the gate,
  the rest locked doors `A` `B` `C`. Each key or plate goes in a room reachable before its
  doorway, a side room when there is one (hard takes the deepest). Large levels have two plates
  behind an all-of combiner. Medium and large put a low wall (0.55 m, above the 0.35 m step) in
  one open doorway of the way, to be jumped. A coin in each room, two in the goal's.
- The proof is the route. `route` in CONFIG is read back from the map: keys and plates in the
  order the way meets their doors, then the goal. The autopilot (F1) walks it by a breadth-first
  search over the map each tick (a locked door counts as open once its key is held, the gate once
  it has sunk), aims at the next tile's centre, turns the move into the camera's frame as a stick
  would be, and jumps a metre before a low wall. Unit tests check 531 levels (59 seeds, every
  size and difficulty): walled, a key for every door, the route reaches the goal, and the goal
  cannot be reached with the blocked doorways shut. The proof budget is the route's length at
  the walk speed, half again, plus six seconds.
- Locked doors: a sensor reaching 0.6 m past each face of the doorway carries the `pickups` kit's
  lock script, and the solid slab is its child. When the key's holder walks in, the lock switches
  itself off (`Inactive` takes the child with it) and takes the key. The gate is the `mechanisms`
  kit's mover on channel `gate`, sinking into the floor in 1.2 s; plates are its switch in button
  mode, so they stay down.
- The player and the knight are entities of the scene (`player` 8, `player-look` 9), not spawned
  by the script: the animation module reads a model's rig and a graph file when a scene loads,
  never during a tick, so a knight spawned by a script has no graph. The camera (entity 1) is the
  `cameras` kit's orbit at 9 m and 52 degrees, which sees over the walls; its id is lower than the
  player's, so the character walks relative to this tick's view (`look_from`). A generated player
  model replaces the knight's mesh and drops the graph: it is drawn without clips.
- Controls: WASD, arrows or the left stick walk; Shift or the left stick's click runs; Space or
  pad South jumps; mouse or right stick turn the camera; R restarts after a win. There is no
  loss and no enemy; deaths for a playtest: none. Sounds: `pickup` (coin), `key` (power-up),
  `open` (door, for a lock and the gate), `jump`, `won`.
- Slots: `player` (the knight until a model exists), `pickup` (the coin), `goal`, `wall`. Keys,
  doors, plates, the gate and the low wall are plain shapes in key colours and the accent.

Fixed generically on the way:

- The genre choices keep what each template means within 850 bytes (decision 0670, raised by
  0690). Ten do not fit at the old lengths: the maze's, the platformer's and the physics toy's
  lines were shortened; the adventure's is 34 bytes. All ten keep theirs. The bound for twelve
  times today's templates (120 names) went from 2,700 to 3,000 bytes (2,938 now).
- The tool listing grows by the template's name and one line in the `Template` choices of the
  `game_*` tools: the `game` group budget goes to 29,500 (29,011; lean 17,485 stays under
  17,500), the biggest tool (`game_brief`) to 12,500 (12,381). The make-game skill's description
  names it "adventure" to stay inside its 500-byte listing.
- The make flow reads 7,540 bytes for an adventure (ceiling 7,600): its six kits make the
  longest list of written files.
- The `characters` kit typed its capsule helper as a query shape, which a `Collider.shape` does
  not accept; the first templates to import the kit (this one and the first-person rooms) both
  hit it, and it is typed as the capsule itself.

## Consequences

A made adventure has one entity per run of wall (a few dozen, merged along rows and columns),
two per key, coin and door, one per plate, the gate and the low wall, and the player with its
knight; nothing is made per tick. The knight's file (0.7 MB) is copied with the `locomotion` kit
into every made adventure. Games made before keep their files; the starter digest moves only
because the interview lists an eighth genre.
