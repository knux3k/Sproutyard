# 0828: Cost boxes are painted again only where they changed

Status: accepted (numbers from the crowd block of decision 0820).

## Problem

When any `NavCost` box moved, changed or went, or an area's ground was read again, every box was
painted again over every cell of every area, and the whole area counted as changed: a crowd's
tile graph was built again from nothing. On 512 x 512 cells one box that moved cost 2.4 ms with
10 boxes, 21 ms with 100 and 215 ms with 1,000 (release, one thread, cloud container).

## Decision

- A cell's cost is a function of the boxes and the ground alone: the box with the largest entity
  id that covers it, else the ground's own cost, else 100. So painting some cells again from that
  rule gives the table a whole paint gives. `engine_nav`'s new private module `costs` does it.
- A flat area keeps the rectangles that wait for paint: the one a changed box covered and the one
  it covers now, and each rectangle of ground read or probed again (a box is tested against the
  ground's height too). Rectangles are painted beside the table, then compared with it, so a cell
  counts as changed only when its last cost is another one.
- The cells whose cost changed are told one by one, as obstacle stamps tell theirs (0826): the
  tile graph is made again only round them. A box that changes no cell changes nothing.
- The whole table is painted when an area is built, probed, restored or has moved since its last
  paint, and when the waiting rectangles hold more cells than it does. That too goes over each
  box's own cells only.
- A change on one area no longer counts as a change on others that have boxes.

Rejected: a count of boxes per cell (an overlap needs the largest id, so a list per cell); change
detection of the components (a box is also placed by its area, and a restore paints from nothing).

## Limits

- Round surfaces paint whole when one of their boxes changed.
- Ground that is read again still counts as a change of the whole area for the tile graph.
- A flow field is built again whole after any change, as before, a slice a tick, and every row
  with a target of its own asks for its route again, `searches_per_tick` a tick.

## Measured

`cargo test --release -p engine-nav --test cost_boxes -- --ignored --nocapture`, same machine:
one box moved costs navigation 0.08 ms with 10 boxes, 0.07 ms with 100 and 0.12 ms with 1,000. A
tick where none moved costs 0.03 ms with 1,000 boxes, as before. State hashes do not move: the 25
example and kit scenes that navigate keep theirs over 300 ticks.
