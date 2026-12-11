# 0691: The tower defence template

Date: 2026-12-11. Status: accepted (package TPL-5). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The number is taken from the A11Y spare (the AI
spare 0670 to 0679 is used up; TPL-7 took 0690 the same way).

## Context

TPL-5 is the fifth starter template. Its package text asks for enemies that follow paths, towers
that are bought and placed, and a proof that is a stated placement. The earlier template, the
arena shooter, is built from kits (decision 0679). The question was how much of this belongs in
a kit and what the proof is.

## Options

1. Enemies from the enemies kit (a `NavAgent` on a navigation area), towers as a new kit.
2. Enemies that follow the path by distance travelled, towers that hit what is in range, all in
   the template's own script, with the menus kit only.
3. Physics bodies and projectiles for enemies and shots.

## Decision

Option 2. The template is `tower` (`crates/engine-starter/src/templates/tower/`), 3D, seen
from above by a fixed camera pitched 62 degrees, no physics.

- The level is a text map, one tile a metre: `S` the gate, `=` the path, `B` the base, `o` rock,
  `.` open ground. The path snakes east and west in lanes four rows apart (two, three or four
  lanes for small, medium and large, 14, 18 or 22 columns wide), the turns a column or two off the
  edge, a few rocks on open ground. A unit test walks 240 maps (80 seeds, every size): one gate,
  one base, one unbroken path longer than 20 tiles, more than 60 open tiles.
- Why not the enemies kit: that kit's enemies walk a `NavAgent` over a baked navigation area
  towards a target. A path of tiles needs no navigation: the position is a distance along the
  path, saved as a number in the game's state, and a restart or a load puts every enemy exactly
  where it was. Nothing in the template bakes, casts or collides, so a tick costs only the script's own loop
  over enemies and towers.
- Why not a towers kit: a tower is 40 lines (cool-down, target, shot). A kit's parameters and
  messages would be longer than that. If a second template needs towers, the lines move out then.
- Enemies: `grunt`, `runner` (fast, weak) and `brute` (slow, 24 hit points, three lives). Their
  hit points grow 12% a wave (`hpScale` by difficulty: 0.9, 1.0, 1.15). Towers: `dart` (50 gold,
  3.0 tiles, 1 damage every 0.35 s) and `cannon` (110 gold, 3.4 tiles, 4 damage every 1.2 s, 60%
  of it to everything within 1.1 m of its target). A tower shoots the enemy furthest along the
  path. Kills pay gold (9, 7, 30), every wave after the first pays 30, selling gives back 70%.
- Waves: 4, 5 or 6 by size; grunts `4 + 2n` (easy), `5 + 2n` (normal) or `6 + 2n` (hard) in
  wave n, runners from wave 3, 2 and 2 on, brutes from wave 4, 3 and 3 on. A wave leaves 6 s
  after the previous one finished leaving, one enemy every 0.9 s, brutes first. Lives 15, 10, 8.
  Starting gold 220, 180, 160.
- The proof is the stated placement. `plan` in CONFIG lists the towers the autopilot buys, in
  order (nine, twelve or fifteen; a dart, a dart, then a cannon). `placement` in Rust picks
  each on the open tile that covers the most path not yet covered, a path tile counting
  1 / (1 + towers already reaching it) and tiles near the base a little more; ties go to the
  first tile in reading order. The autopilot buys the next one whenever the gold is there and
  leaves the waves to their countdown. A person can read the placement, and a change to the
  tuning that makes a level unwinnable shows as a failed autopilot test at `game_make`.
- Controls: a cursor moved by WASD, arrows or the left stick (one tile at once, repeating after
  0.2 s), Space or pad South buys the chosen tower, Tab or the left trigger switches, X or pad
  West sells, N or the right trigger calls the next wave early. The pointer is not used. The
  cursor is green where the chosen tower can be bought and red where not.
- Sounds: `kill` (coin), `place` (power-up), `leak` (hurt), `won`, `lost`. Deaths for a
  playtest: `leak`.
- Slots: `player` is the tower, `enemy` the slime, `pickup` the coin that rises where an enemy
  died. Models are placeholders until generated: a block, a round head and a barrel that turns
  to its target.
- Levels checked by the autopilot at `game_make`: every size and difficulty on seed 1, and
  every size at hard on seeds 2 and 3 (15 levels, all won on the first try). With nobody
  playing, the game is lost (checked on a medium hard level by a 6,000 tick scenario).
- `examples/starter-tower` is a made game (handoff skill copies left out, as for the others),
  stability modes `starter-tower` and `starter-tower-render`, reference image
  `examples/reference/starter-tower.png` (`starter.rs`, test 11).

What "one folder and one line" did not cover, fixed generically here:

- The keyword reader takes the first template whose words the prompt has. A tower defence prompt
  says "waves" as often as an arena one does, so `tower` sits before `arena` in the table and has
  no word that an arena prompt would use ("base" and "turret" were left out for that reason).
  "tower" left the reader's list of genres without a template.
- The genre choices keep what each template means within 800 bytes (decision 0670). Five do
  not fit at the old lengths, so the tower's line is 69 bytes; all five keep theirs. The bound
  for twelve times today's templates (sixty names) went from 1,536 to 1,900 bytes (1,820 now);
  the point of that test, names only past the budget, is unchanged.
- The starter digest moves (`6edc69dad2428ad2` to `201d8123c59bc80e`) only because the
  interview lists a fifth genre. With the template unregistered the old digest comes back (run
  here), so no made game changed. The make flow reads 7,160 (maze), 7,115, 6,420, 6,945 and
  5,948 bytes (tower, 429 sent, no enemy count or goal questions); the ceilings (460, 7,600)
  hold.
- The tool listing grows by the template's name and one line (57 characters) in the `Template`
  choices of `game_interview`, `game_brief` and `game_make`: the `game` group budget goes to
  25,500 and 15,500 lean (25,181 and 15,187), the biggest tool (`game_brief`) to 10,900
  (10,849).

## Consequences

A made tower game has one entity per path tile at the start, a few for rocks, gate, base and
cursor, then one per enemy, four per tower and one per shot in the air. Random-input stability
in a debug build (timing not checked): 600 ticks, no growth over 0.2 MiB. Games made before keep
their files, and the other templates' output is unchanged. TPL-7 and later templates meet the
same genre-name budget: past five, a template's meaning is named only.
