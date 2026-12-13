# 0742: The first-person rooms template

Date: 2026-12-12. Status: accepted (package TPL-3). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The number is the first free one after the card game's
(0741); the kits page's AI spare is used up.

## Context

TPL-3 asks for a starter that walks rooms, reads things, uses things and has one puzzle chain,
with a proof that walks it. Its package lists the characters kit (KIT-9) and the interact kit
(KIT-16) as needs.

## Options

1. A script that does its own walking, looking and use prompts.
2. A template built on the two kits: the player is the characters kit's body and eyes, the
   prompt and highlight are the interact kit's, the game script only builds the rooms and
   keeps the chain.

## Decision

Option 2. The template is `rooms` (`crates/engine-starter/src/templates/rooms/`). Its name is
not `explorer`: the shared playtest code already uses that word for a kind of player, and a test
keeps template names out of shared code.

- The level is text, one tile a metre: `#` wall, `o` pillar, `.` floor, `P` start, `n` note,
  `k` key, `c` chest, `l` lever, `D` locked door, `G` exit. Rooms are 7 by 7 tiles in a row (3,
  4 or 5 by size), joined by one door each on a row away from the corners. Things are two
  tiles or more apart and every floor tile is reachable with the doors open (a test over 540
  levels).
- The chain: every room but the last has one way to its door: the key (easy and the first room
  always), the key in a chest (normal, half the rooms) or a lever (hard, a third of the rooms).
  The room's note says which. The last room has the exit.
- The player is scene entity 7 with the characters kit's script run from the game script
  (`role: "player"`), its eyes entity 1 (the lowest camera, so the one drawn). Walk 3.5 m/s, run
  6, the kit's jump, crouch and steps. The interact kit shows the prompt and highlight and uses
  things; the character's own interact ray is switched off so a thing is not used twice.
- Things are entities with `Tags usable` and a `role: "thing"` script that tells the game it was
  used; the game keeps the chain (keys held, doors open, notes read) in its script state.
- The autopilot is the proof: per room it reads the note, takes the key, opens the chest or
  pulls the lever, uses the door, walks the shortest way (breadth first over the tiles, shut
  doors and things are walls) and uses a thing within 1.5 m. A medium level is finished in 12
  s of play (large and hard in 14 s). It sets the look (yaw) directly, as a script may.
- Controls: WASD or stick, mouse, right stick or arrows look, Space jump, Ctrl or C crouch, E
  use, R restart after a win, F1 autopilot. There is no loss and no death. Sounds: `take`,
  `read`, `unlock`, `won`.
- Slots: `pickup` (the key), `goal` (the exit) and `wall`; no player slot (nobody sees the
  body).
- `examples/starter-rooms` is a made game (handoff skill copies left out), with stability modes
  `starter-rooms` and `starter-rooms-render` and `examples/reference/starter-rooms.png`
  (`starter.rs`, test 15, drawn at tick 20 with no input).

Fixed generically on the way:

- A template may bind `move_x` itself (here without the arrow keys, which look): the playtest
  goal lists it once.
- The genre choices keep their meanings within 850 bytes: the tower's, the arena's and the
  physics toy's lines were shortened; the bound for twelve times today's templates (108 names)
  went from 2,500 to 2,700 bytes (2,675 now).
- The tool listing grows by the template's name and one line: the `game` group budget goes to
  28,500 and 17,500 lean (28,306 and 17,062), the biggest tool (`game_brief`) to 12,200
  (12,099).

## Consequences

A made game has one entity per wall tile and per thing at the start (about 100 for a medium
level) and nothing per frame beyond the two kits' scripts. Random input found one fault the
autopilot cannot: the interact kit's prompt keeps following a thing after it was destroyed, and
a snapshot of that world does not load. The game points the prompt at the player before it
destroys a key or a door. The kit keeps that gap (a kit never changes the engine, and it
retargets the prompt only when another thing is in reach); the open question is for KIT-16.
The starter digest moves because the interview lists a ninth genre and three meaning lines were
shortened.
