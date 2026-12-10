# 0679: The twin-stick arena shooter template

Date: 2026-12-09. Status: accepted (package TPL-1). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics).

## Context

TPL-1 is the fourth starter template and the first one built only from kits: movement
(`topdown`, KIT-8), the gun (`weapons`, KIT-11), the enemies (`enemies`, KIT-10), hit points
(`health`, KIT-1) and the menus. The earlier templates script their own rules. The question
was how much a template has to add on top of kits, and what "won" means when there is no goal
tile.

## Options

1. Waves from the spawners kit (KIT-5) and a goal to reach after the last wave.
2. Waves kept in the template's own script, each enemy spawned with the enemies kit's body
   and a navigation agent, and the game won by clearing the last wave.
3. Enemies placed on the map like the maze's, with no waves.

## Decision

Option 2. The template is `arena` (`crates/engine-starter/src/templates/arena/`), 3D, seen
from above by a fixed camera pitched 62 degrees:

- The level is a text map like the other templates (one tile is one metre): `#` the border,
  `o` cover blocks mirrored left to right and top to bottom, `S` enemy gates two tiles in from
  the walls (navigation blocks cells within clearance of a wall), `*` health packs and `P` the
  start in the middle. A breadth-first check keeps every floor tile reachable.
- `waves` in CONFIG lists chasers and shooters per wave (3, 4 or 5 waves by size, shooters from
  the second or third). After the field clears, the next wave leaves the gates `waveDelay`
  seconds later, one enemy every `spawnEvery`. Clearing the last wave wins. Losing all health
  loses. Health packs, and every cleared wave (`waveHeal`), heal one point each.
- Why not the spawners kit: an enemy needs a `NavAgent` on the scene's navigation area and
  the enemies kit's parameters, and each wave has a different mix. A spawner spawns one
  prefab at a steady count. The wave loop is about 40 lines of the game script.
- The `NavArea` is in the scene ops (entity 7), not spawned by the script. Navigation is
  built only for an area in the loaded world (decision 0351), and the bake sees every
  collider, so the player spawns 0.1 s after the start.
- The enemies' eyes are at the height the player's shots fly, so what can see the player can
  be shot back. Enemies have a kinematic body and a collider so the gun hits them.
- Tuned numbers by difficulty (enemy hit points, speed, seconds between shots): easy 10, 2.2,
  3.0; normal 8, 2.6, 2.2; hard 6, 3.0, 1.7.
- The autopilot plans every 6 ticks. It runs a breadth-first search to depth 4 over the
  tiles, scoring each one by distance from enemies (chasers count more), penalties next to
  walls and next to enemies, and the nearest enemy when none is in sight. Health packs count
  when it is hurt, and the last pick gets a small bonus so it does not dither. A tile with a
  clear line of fire at the nearest enemy scores `SHOT_BONUS` more. That test is a ball shape
  cast, so tiles are tried best first and only while the bonus could still win: a few casts
  per plan instead of 41. It fires when a ball the size of the shot can reach the target
  from the muzzle, and dodges a chaser within 1.3 m. Every size and difficulty sampled
  (37 levels) won on the first seed.
- `examples/starter-arena` is a made game (handoff skill copies left out, as for the physics
  toy). It has stability modes `starter-arena` and `starter-arena-render` and reference image
  `examples/reference/starter-arena.png` (`starter.rs`, test 10).

What "one folder and one line" did not cover, fixed generically here:

- `enemy_mark` may be `'\0'`: the enemies are not on the map. The README then leaves out the
  enemy count, and the STATE.md row says "enemies in waves". Its own README section says how
  many.
- The interview no longer asks for art for a slot the template does not have (`enemy` for the
  physics toy, `goal` for the arena), and the pitch leaves out "and reach ..." without a
  `goal` slot.
- The starter digest moves (`48ccf444cb92621a` to `6edc69dad2428ad2`) only because the
  interview lists a fourth genre. With the template unregistered, the old digest comes back.
  The make flow of a maze reads 7,055 bytes (was 6,870) and a platformer 7,010 (was 6,626).
  A physics toy reads 6,315, one more genre choice less its enemy question. The read ceiling
  goes from 7,000 to 7,600.
- The tool listing grows by the template's name and one line in the `Template` choices of
  `game_interview`, `game_brief` and `game_make`, in their input and answer schemas. That line
  is cut to 100 characters. The all limit goes to 432,000 (431,915 with desync reports on
  main), and the biggest tool (`game_brief`, 10,631 bytes) to 10,750 (`engine-agent` test
  `output_budget`).
  Each later template costs about 800 bytes of the listing this way.

## Consequences

A made arena game runs about 18 entities at the start and up to about 140 with a wave, the
gun's projectile pool and the navigation agents. Release stability with random input
(including the autopilot switched on and off) measured tick p99 1.1 to 1.5 ms on a 4-core
cloud CPU, inside the mode's 2 ms. The template needed no engine change. Games made before
keep their files, and the other templates' output is unchanged.
