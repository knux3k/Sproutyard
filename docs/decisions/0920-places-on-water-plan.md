# 0920: Places built on water planned as nine packages, after measuring today's sea

Date: 2026-12-24. Status: accepted. On decisions 0310, 0372, 0483, 0492, 0626, 0821, 0863.

## Problem

A game wants towns that float: storm surge, great waves, many loaded floats roped together,
crowds that walk from one to the next, swimmers and boats, buildings that ride, and all of it
drawn far away, on coarse water (4 to 8 m cells). Much of it looked present in the code. This
record says what is, from reading and from trial runs, and what is planned.

## Measured

Release, 4 shared cloud cores, on the banded step's branch (0863), throwaway tests: a channel
4 cells wide and 3 km long, a half cosine rise let go at a closed end (its outgoing wave is half
as high); 60 ticks a second, `every` 4. Height left of a wave made by a 3 m rise 200 m long on
10 m of water, water of viscosity 0, against the distance sqrt(g h) t:

| 8 m cells | 297 m | 594 m | 891 m | 1,189 m | 1,486 m |
|---|---|---|---|---|---|
| today | 86 % | 51 % | 18 % | 14 % | 9 % |
| one signed flow a face (trial) | 95 % | 108 % | 97 % | 100 % | 100 % |

- 4 m cells and stepping every tick lose as much, so neither resolution nor step length is the
  cause. Each face holds two one-way pipes: a pull against the flow slows one and starts the
  other, and the second is then taken off the first, so a flow is braked twice. The trial lets
  a pipe start only with what is left once it has stopped the one against it.
- The trial failed six tests of the fluid crate, not studied one by one; two of them expect a
  settled level after a fixed time. So it is opt-in.
- With the built-in water (viscosity 0.05) the trial's wave still keeps only a third after a
  minute.
- Storm: 30 m/s along 1 km lifts the shore 1.6 cm in 4 m of water, as the formula says.
- Floats: a 10 m raft of 400 kg/m3 floats at its depth on 8, 4 m cells and rides a passing wave.
  The same raft of 300 kg/m3 with a 9 t house 5 m high floats 0.45 m too deep: the body probe
  spreads the volume over the box round all colliders. The body pass skips round fields.
- 300 rafts on a moving 512 m sea: 0.62 ms mean, 1.24 ms p99 a whole tick; with 285 rope
  joints 0.87 and 1.36 ms.
- A 2 km sea (256 x 256 cells of 8 m) woken by a rise along one side: 1.2 to 1.5 ms in its first
  ticks, 1.5 ms mean and 2.6 ms p99 over a minute in bands. A 1 km sea stirred by a 1 m pour was
  still awake after 30 minutes, with either step.

Not measured: round worlds, `calm` while a storm crosses, crowds on many areas, Windows.

## Decision

- Nine packages on `docs/ai/roadmap/water-towns.md`: PHY-21 waves that keep their height, PHY-22
  storm surge, PHY-23 floats that carry, tilt and sink, PHY-24 ropes, PHY-25 structures that
  ride, NAV-11 crowds and paths over moving platforms, NAV-12 swimmers and boats, ANI-19
  swimming, WLD-29 far views of things that move. Numbers 0921 to 0929, one each. None starts
  before a game asks.
- Round worlds come first: the first use is a round world of about 1.3 km radius with one sea of
  about 2 km for great waves. So floating on round fields is the first step of PHY-23, and PHY-21
  and PHY-22 measure these flat trials again on a round world before they build on them.
- The long-wave step is an option on the field, not a repair of the default, because it moves
  every fluid hash. Making it the default is a later choice with a migration.
- Surge is a lean the game sets per kilometre, not a stronger wind: the wind's push is capped,
  and depends on depth in a way a game would have to undo.
- Rows stay in their platform's own space and routes go over a small graph of platforms, so
  motion costs navigation nothing and a broken rope changes one edge. One grid over the whole
  moving town was set aside: every tick would change its cells.
- Not planned: floats that raise the water in cells over 1 m, ropes that wrap or collide, or rows
  that slide on a tilting deck.

## Focuses

Modularity: components beside what is there, each usable alone. Context: one page. Performance:
each package states a cost beside the sea's; a whole round world of waves does not fit a headset
frame, and the page says so. Graphics: sagging ropes and stand-ins that move.
