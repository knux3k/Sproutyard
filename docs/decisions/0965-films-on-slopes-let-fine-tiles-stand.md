# 0965: Films left on a slope let a fine tile stand still

Date: 2026-12-28. Status: accepted. Extends decision 0960 (`FluidSettle`). Focus 3 (performance).

## Problem

Water that drew back from a slope in fine tiles left a film on it, half a millimetre deep or a
little more. Films just over the type's rest depth creep downhill about a cubic centimetre a
step, and one moving cell keeps its whole tile stepping. On a shore of 4 m cells with a cross
of five tiles this went on past 30,000 ticks, with `FluidSettle` and without. Two things fed it:

- each cubic centimetre that crossed a tile's edge woke the tile;
- the coarse grid took a tile's level from the mean of its wet cells. A film high on the slope
  lifted that mean over the water beside it, so the coarse grid kept drawing water out.

## Decision

All of it only on fields with `FluidSettle` and a `level_mm` over 0.

- **Films do not count.** Cells holding at most 1 mm are left out of the level a tile shows
  the coarse grid. A coarse cell with nothing but films sends nothing over the tile's edge; it
  still takes water.
- **A calm tile stands.** Take `level_mm` of water over the whole tile. A step in which less
  than that would flow in a second, all faces of the tile added up, is calm. After 120 calm
  steps in a row the tile stops stepping. The limit follows the tile's size and the step.
- **What wakes it.** At once: water added or taken by an operation or a source, changed
  ground, a block put in, moved or taken away, a change of the held wind, the component coming
  or going. Over the edge: once `level_mm` over the whole tile has crossed, both ways added up.
  Less than that is taken in while it stands, so no volume is lost. A tile beside one that
  steps steps with it, as before.
- **It is saved.** A tile's text in `FluidFine::tiles` gains whether it steps, its count of calm
  steps, what crossed its edge, and the wind it came to stand in. A loaded game runs on the
  same. Text without these still loads. Without the component the text is as before.

A tile that stands sends nothing to a tile beside it that steps, although its films' last
outflow is still on record. Reading that would have made water from nothing.

Rejected:

- a settling rule on every face of a fine tile: more work in the inner loop of the step, and a
  film's flow is pulled by the slope, not by a small head, so the rule of 0960 does not fit;
- letting films soak in or dry: it changes the amount of water, which is for a game to choose.

## Limits

- Films stay where they are when the tile stands. They are thinner than the 2 mm a surface is
  drawn from by default.
- A trickle that moves less than the limit goes on in bursts: the water waits at the edge of
  the tile until enough has come to wake it.
- In wind without `FluidWindRest` a tile is stirred every tick, as before, and does not stand.
- Fields that already have `FluidSettle` get new hashes. Others keep theirs.

## Results

Ticks until nothing steps, 200 litres poured on the slope round a pond with 4 m cells and five
tiles of 16 x 16 cells:

| Tiles lie | Before | After |
|---|---|---|
| on the shore | over 30,000 | 2,731 |
| higher on the shore | over 8,000 | 5,631 |
| on bare slope | over 30,000 | 2,963 |
| on bare slope, 2,000 litres | over 8,000 | 3,527 |

A stream of 1 to 5 litres a second through the tiles brings as much water to the pond in 12,000
ticks as without the component (within 5 %).

## Tests

`crates/engine-fluid/tests/settle.rs`: shores and bare slopes rest; a standing tile wakes for
water, a block put in and taken away, and a wave, and not for nothing; a load gives the same
hash and runs on the same while it counts, while it stands and in wind; the stream; the
component taken away and put back; volume exact throughout. The tests of 0960 pass unchanged.
