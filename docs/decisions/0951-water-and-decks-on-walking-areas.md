# 0951: Walking areas read water depth, and decks carry the way over it

Status: accepted (0950s are free numbers outside the roadmap's).

## Problem

Walkers did not see water. A game had to turn depth into `NavCost` boxes or obstacles itself, and
water that moves would have made routes again all the time. An area has one ground height per cell,
so a bridge over deep water could not stay open once the water below it closes cells.

## Decision

- `NavWater` beside a flat 3D `NavArea` of one floor: up to four `bands`, each a `depth` from which
  it counts and a `cost` that multiplies the cell's own (0 closes it). Navigation asks the core
  seam (`FluidAccess::depths`, 0899, and the new `FluidAccess::surfaces`), not the fluid module.
  Depth is the water above the cell's own ground, never more than the field's.
- The area is read in turn, `cells_per_tick` cells (4,096) a tick, in the effects stage, after the
  fluid stepped. What changed is put in force together at the end of each round (`water.rs`).
- A cell goes deeper in the first round that finds it so. It goes back when every round of `settle`
  seconds (5) found it shallower, into the deepest band those rounds found, and depth must fall
  `hysteresis` (0.05 m) below a band to leave it. A cell that comes back soon after it left waits 4
  and then 16 times as long. So waves stop changing cells, and no route is asked for again.
- Only cells whose band's cost is another one are painted and told to routes, as in 0826 and 0828.
- `NavDeck` on any entity (a bridge): `surface`, `width` along its X, `length` along its Z, `top`
  above its origin, turned and tilted by its `Transform`. Cells whose centre is strictly under it
  take its height in place of the ground's and are open; the ground's own values wait beside the
  grid and follow the ground while the deck stands. Where decks overlap the higher counts.
- A step beside a deck closes the lower ground, as at any ledge, but not the deck, so a narrow deck
  stays open to its edges. Something that rises over a step beside it does close it.
- Cells a deck came to or left are read again at once, beside the round: a bridge opens on the tick
  after it is seen, and the river closes on the tick after the bridge is gone.
- Bands, settling, the round and the ground under decks are saved with navigation, only for areas
  that have them: other saves keep their bytes.

Rejected: a box that only exempts cells from water (rows would walk at the bed's height);
`NavFloors` for bridges (its floors come from casts and it does not follow the ground);
settling by whole areas (one wave would hold up a draining lake elsewhere).

## Limits

- No round surfaces, 2D areas or `NavFloors`; one fluid field, the one with the lowest scene id.
- The way under a deck is not walkable.
- Any change still makes every row with a target of its own ask again (0826), so a flood that
  rises for minutes makes routes again at most once a round (64 ticks on 512 x 512 cells).
- Drying ground opens `settle` seconds late, up to 16 times that where water comes and goes.
- Within a step (`step_height`) of the ground, heights blend at a deck's edge, as on any slope.

## Later

- Costs by kind or row (tall people, animals, swimmers): keep `now`, the band per cell, as it is,
  and give each class of walkers its own factors per band. Closing then moves from `blocks` to the
  class, and fields and tile graphs are kept per class in use, as size classes would be.
- Round worlds: rounds, settling and bands work on cell numbers, whatever the shape. The read needs
  the strip point of a cell (`RoundMap` in `ground.rs`; the fluid seam takes strip coordinates
  there) and depth along the cell's own up; repainting needs rectangles per face. Decks need a
  height along up as well.

## Measured

`cargo test --release -p engine-nav --test water -- --ignored --nocapture`: 512 x 512 cells, 4,096
read a tick, 500 rows with targets, 4 threads, cloud container, over a sea made of numbers.

| Case | Navigation, median ms | Crowd, median ms | Ticks of 640 with a change |
|---|---|---|---|
| No water | 0.01 | 0.57 | 0 |
| Still water | 0.19 | 0.58 | 0 |
| Waves, settled | 0.19 | 0.54 | 0 |
| Waves, `settle` 0 | 0.23 | 0.57 (p99 1.2) | 10 |
| A deck of 4 x 40 m, ticks it moved | 0.23 | 1.11 (p99 2.1) | 51 |

The reads alone are 0.2 ms there, so an area where nothing changes costs what its reads do. State
hashes of the 25 example and kit scenes that navigate do not move.
