# 0739: The grid puzzle template

Date: 2026-12-11. Status: accepted (package TPL-4). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The number is the first free one after the roadmap's
own blocks (the AI spare 0670 to 0679 is used up).

## Context

TPL-4 asks for a starter that pushes blocks onto targets, where a solver proves each generated
level and gives its move count. Its package lists KIT-18 (grid games) as a need.

## Options

1. Build the game on the grid kit (boards, turns, selection) and add a push rule.
2. A template with its own small script and a solver in the template's Rust, menus kit only.

## Decision

Option 2. The template is `puzzle` (`crates/engine-starter/src/templates/puzzle/`), 3D, seen from
above by a fixed camera pitched 62 degrees, no physics.

- Why not the grid kit: that kit is for turn-taking games between players (pick a piece, pick a
  square, rules as one function, undo of whole matches). A push puzzle has one actor and a rule of
  ten lines, and the kit's `Rules` shape would carry more than the rule does. KIT-18 stays the
  right base for the card and board template (TPL-9).
- The map is text, one tile a metre: `#` wall, `.` floor, `t` target, `*` crate, `@` start, `+`
  start on a target. Boards are 8x8 with 2 crates (small), 10x9 with 3 or 10x9 with 4 crates
  (medium, large), a few single pillars inside.
- Levels are made backwards: crates start on the targets and the player walks at random for 150
  steps a crate, pulling the crate behind it into the tile it leaves 90% of the time and keeping
  its direction 65% of the time. Whatever that produces is solvable by construction; the solver
  still checks it, because a level that is not solved is thrown away.
- The solver is a breadth-first search over pushes. A state is the crate cells plus the lowest
  cell the player can reach, so walking costs nothing in the search; a push into a corner that
  is not a target is dropped; at 15,000 states a try is abandoned. Then the walks between pushes
  are filled in. It is push-optimal, not move-optimal, so a person may beat `par`. Up to 24 tries
  are made per level: easy stops at the first with 6 pushes, normal at 11 (3 more for each crate
  past two), hard keeps the hardest of all its tries. Levels have 6 to 16 pushes.
- The proof is the move list. `solution` is in CONFIG; the autopilot (F1) plays one move every 6
  ticks and the game is won when every crate is on a target. The proof budget is the move count
  times 6 plus 120 ticks. A unit test replays the solver's moves with the script's own rule in
  Rust on 27 levels (3 seeds, every size and difficulty).
- Controls: WASD, arrows or the left stick move one tile and push, a held key repeats after 12
  ticks, then every 6; Z or pad West undoes (a stack in script state), R restarts. Sounds:
  `push`, `placed` (a crate lands on a target), `won`. There is no loss; deaths for a playtest:
  none.
- Slots: `player` the robot and `pickup` the crate. The marks, walls and floor are plain
  shapes in the accent and background colors; there is no goal slot, the marks are the goal. A crate on a target is smaller and its mark dims.

Fixed generically on the way:

- The genre choices keep what each template means within 800 bytes (decision 0670). Seven do
  not fit at the old lengths: the platformer's line lost 41 bytes, the maze's 21, the arena's 49
  and the physics toy's 30; the puzzle's is 39 bytes. All seven keep theirs. The bound for twelve
  times today's templates (eighty-four names) went from 2,100 to 2,300 bytes (2,251 now).
- "puzzle" left the reader's list of genres without a template.
- The tool listing grows by the template's name and one line in the `Template` choices of the
  `game_*` tools: the `game` group budget goes to 27,000 and 16,500 lean (26,681 and 16,087),
  the biggest tool (`game_brief`) to 11,500 (11,449).

## Consequences

A made puzzle game has one entity per wall and floor tile at the start, one per target, crate and
the player, nothing per move. Games made before keep their files; the starter digest moves only
because the interview lists a seventh genre and four meaning lines were shortened.
