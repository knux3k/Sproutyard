# 0493: Crowd bands: near rows steer, middle rows walk the field, far rows move in slices

Date: 2026-12-09. Status: accepted. Package NAV-5.

## Decision

A row's band is the world cells module's answer for its position (`CellAccess::band`,
package WLD-11), checked every 8 ticks per row (rows spread over the 8 by index). Without
world cells every row is in band 0.

- Band 0: rows steer as navigation agents do (decision 0232: predicted close approaches and
  a push apart, 12 neighbours within 3 m), every tick, among band 0 rows only.
- Band 1: rows walk the flow field at full speed every tick, with no avoidance.
- Band 2 and beyond: rows move in the slow system `nav.crowd_far` (package CORE-10, period
  30 ticks). At the end of each pass the module groups the far rows by crowd, goal and cell;
  the groups are the slow system's units, so the far bands cost grows with occupied cells, not
  rows. Each row of a group walks down the field, cell centre to cell centre, as far as its
  speed takes it in the ticks since it last moved.

A row keeps its row, its place and its goal when it changes band: bands only change how
often and how carefully it moves.

## Why

- The band is the shared answer every module scales by (decision 0378), so crowds, sound
  and fluids agree on what is near.
- A check every 8 ticks: anchors move at walking pace and a band late by 0.13 s is not
  seen. With a cheaper count of the goals in use it took the 10,000 row crossing's quiet
  tick from 1.18 to 0.92 ms.
- Band 1 without avoidance: in the test crossing a tick with 2,300 rows in band 1 and none in
  band 0 costs 0.9 ms in all; about 2,000 rows in band 0 add 0.8 ms. Overlaps are not seen at
  that distance, and rows coming nearer spread out by the push of band 0.
- Far rows in slices: the slow system gives the pass a fixed share of ticks whatever the
  machine, so the work is the same on every machine and thread count.

## Consequences

- Far rows reach cell centres and stack there; they spread again in band 0. Counts per cell
  (`crowd_info`) are what a game reads of them.
- Without `WorldCells` a large crowd is all band 0 and costs the most.
