# 0829: Crowd rows heed cost boxes

Status: accepted (last number of the crowd block of decision 0820).

## Problem

The flow fields and the tile graph's searches counted cell costs (`NavCost`, ground layers), and
then rows cut the corner they had been given: every shortcut asked only whether the straight line
was open. A row walked straight through mud laid across its way, by a shared field or by a route
of its own, and did not take a road beside it. `NavAgent` routes had the check since 0487.

## Decision

Where an area has a cost table, a shortcut must be no dearer than the way it replaces:

- the cell a field row looks ahead to costs no more in a line than down the field;
- a row on its own route passes a corner in sight only when the line past it costs no more;
- inside a tile whose cells differ in cost a leg between doorways is searched, not drawn straight;
- a doorway sits at the middle of its open run. Where part of the run is cheaper (a road over the
  tile's edge, the dry end of a muddy one), the middle of the longest cheapest stretch is a second
  doorway. One more at most, so gradients in the ground's layers cannot fill a graph.

Areas without costs take none of these branches: their routes and state hashes stay.

## Limits

- Of two roads over the same 16-cell edge one gets a doorway; a route can use the other only by
  leaving it at the edge.
- A row pushed aside by others can clip the corner of dear ground for a few ticks.

## Measured

`cost_boxes` timing (500 rows, all asking again every tenth tick because a box moves), the
crowd's median time a tick: 1.1 ms before and after with 10 boxes, 1.3 to 1.6 ms with 100, 1.6 to
2.5 ms with 1,000. Without boxes nothing changes.
