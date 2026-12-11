# 0690: The endless runner template

Date: 2026-12-11. Status: accepted (package TPL-7). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics).

## Context

TPL-7 is a starter template for an endless runner: seeded obstacles at rising speed, proven
by reaching a stated distance. It needs AI-6 (templates as a table) and KIT-7 (platformer
movement), both on main. The other templates build a whole level as entities at the start and
end the game at the goal. A runner has no end, and the proof still has to be a fact: the
autopilot got somewhere, and doing nothing does not.

## Options

1. Obstacles made up while the game runs, from the game's random stream, with a distance
   counter as the goal.
2. A finite seeded level as a text map, like the other templates, as long as the stated
   distance. Past its end the last stretch repeats at top speed.
3. The platformer template with a flag that makes the hero run by itself.

## Decision

Option 2. The template is `runner` (`crates/engine-starter/src/templates/runner/`), 2D side
view, kits `platformer` and `menus`:

- The level is a text map of 12 rows (one tile is one metre): flat ground, `P` the start, `G`
  the finish banner exactly `distance` columns on (200, 300 or 450 by size), gaps in the
  ground, `^` spikes, `e` fliers and `*` pickups. Option 1 would put the obstacles outside
  what the level tests can check; here they are data, and five unit tests read them.
- The hero runs by itself. The speed rises in a straight line from `speedStart` to `speedTop`
  over the first `ramp` metres (six tenths of the distance) and stays there: 5 to 9 m/s
  easy, 6 to 11 normal, 7 to 13 hard. The one control is the jump of the platformer kit
  (`move.step` with `run_speed` set each tick), with its coyote time, jump buffer and lower
  jump when let go early.
- Every obstacle is sized for the speed where it stands. A jump lasts 0.81 s (13 m/s up,
  gravity 32), so a gap is at most `gap_max(speed)` tiles (2 to 4), spikes `spike_max` (1 to
  3), and the next obstacle starts at least `spacing(speed)` tiles on (a full jump's length
  and two tiles to land). A flier hangs three tiles up, only where no needed jump passes:
  it punishes a jump nobody had to make. Integer arithmetic only, so a seed gives the same
  level on every machine.
- Passing the banner sets `result` to `won` and the event `won`, once. The run goes on:
  columns past the banner map back into the stretch from `loopStart` (the end of the ramp) to
  the banner, which holds at least two obstacles and none across the seam. `result` stays
  `won`; running out of lives after it is the event `over`, before it `lost`. So "endless"
  and "the proof reaches a stated distance" are both true, and the pinned tests stay what
  the other templates pin.
- Lives: 5 easy, 3 normal and hard. A hit costs one and makes the hero safe for a second; a
  fall costs one and sets the hero on the next plain ground, safe for half a second. A level
  has more obstacles than lives, so an idle run loses (in 6 to 10 seconds on the samples).
- Entities exist only for the columns within reach of the camera (`stream` in `game.ts`):
  about 26 columns, around 90 entities, however far the run goes. A soak of 108,000 ticks
  with random input ends with no memory growth.
- The autopilot looks up to 24 columns ahead for the next gap or spikes and jumps so the top
  of the jump is over its middle. On 18 sampled games (every size and difficulty, two seeds)
  it won on the first seed; on nine of them it ran a minute past the banner without a hit.
- `examples/starter-runner` is a made game (handoff skill copies left out, as for the physics
  toy and the arena). It has stability modes `starter-runner` and `starter-runner-render` and
  reference image `examples/reference/starter-runner.png` (`starter.rs`, test 11).

Why not option 3: the platformer's level is built for standing still, turning back and a
timer. A runner's level has to be built for the speed, and that is the whole template.

What "one folder and one line" did not cover:

- The runner is the sixth template. The tower defence template (decision 0691) landed on main
  first, with its own raises; the table now reads maze, runner, platformer, physics, tower,
  arena.
- The template is registered before the platformer, because the keyword reader takes the
  first match in table order and "runner" was a platformer keyword. A prompt with "endless",
  "runner" or "infinite" now makes a runner. The platformer's folder is unchanged; its
  "runner" keyword no longer wins.
- The starter digest moves (`201d8123c59bc80e` to `217e8f11291ee0ae`) only because the
  interview lists a sixth genre. With the template unregistered, the old digest comes back.
  The make flow of a maze reads 7,240 bytes (was 7,160), a platformer 7,195 (was 7,115), a
  physics toy 6,500, an arena 7,025, a tower defence 6,028; a runner sends 408 and reads
  7,023. The flow's ceilings (460 sent, 7,600 read) are unchanged.

With six templates four shared checks were over. The owner agreed to loosen them for this
package, none past the limit allowed:

- The genre question's allowance for meanings (decision 0670) goes from 800 to 850 bytes
  (allowed up to 900). By the count in `fit_means`, six meanings need 845. The runner's
  meaning is shortened to 40 characters ("2D auto-run, ever faster; jump over gaps") so that
  the scale test below fits.
- AI-11's scale test asks twelve times today's templates, now 72, to keep the genre choices
  small. Their list is 2,099 bytes, so the bound goes from 1,900 to 2,100.
- The biggest single tool goes from 10,900 to 11,250 bytes: `game_brief` is 11,171.
- The `game` group's listing budget goes from 25,500 to 26,000 bytes (measured 25,986) and
  from 15,500 to 16,000 lean (measured 15,670). The default (`core`) listing does not hold
  the `game_*` tools and its ceiling is unchanged.

These raises do not settle how a seventh template fits: a plan refresh should say how
templates are listed (the tool schemas and the genre question) and how many the question has
to hold.

## Consequences

Each template costs about 450 bytes of the `game_*` tool listing: its name and one line, in
the input and answer schemas of `game_brief` and `game_make` and the input of
`game_interview`. The runner's line is 108 characters.

Positions are 32-bit floats. At top speed the hero is 65 km out after about 85 minutes,
where a position step is 8 mm; a run of many hours would start to show it. Nothing resets
the position.

Debug tick p99 with random input is 1.6 ms over 600 ticks and 2.3 ms over 108,000 (budget
2 ms, checked in release builds only).
