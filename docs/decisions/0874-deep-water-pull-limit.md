# 0874: Deep water is pulled as if no deeper than half a cell a step

Date: 2026-12-24. Status: accepted. On decisions 0477 and 0468. Focus 3 (performance: a
stable step needs no extra steps).

## Problem

Small cells over deep water blew up. With 0.25 m cells at 1/60 s, 240 litres poured into a
sea 8 m deep raised waves of about 15 m that never died, and 14 m deep made 21 m; 2.5 m to 6 m
stayed calm. A wave runs at sqrt(g h), and the pipe step goes unstable once a wave crosses
about half a cell a step (Courant number sqrt(g h) dt / dx near 0.5, measured on a flat sea
for 0.25 m, 0.5 m and 4 m cells: 0.51 held, 0.57 grew without end). The depth that counts is
the face's, which includes a pour standing in its cell, so a pour can cross the line in
water shallower than the line itself. The coarse step has the same limit at its own cell and
step: 4 m cells every 4 ticks go at 92 m, 8 m cells at 367 m.

| cell | step | unsafe deeper than |
|---|---|---|
| 0.125 m | 1/60 s | 1.4 m |
| 0.25 m | 1/60 s | 5.7 m |
| 0.5 m | 1/60 s | 23 m |
| 1 m | 1/60 s | 92 m |
| 4 m | 4/60 s (every 4 ticks, bands too) | 92 m |
| 8 m | 4/60 s | 367 m |

## Decision

A face's pull uses its depth up to `grid::deep_um(cell_mm, dt)`, the depth whose waves cross
half a cell a step ((0.5 dx / dt)^2 / g), and no more. Deeper water is pulled as if it were that
deep: its waves run at half a cell a step instead of sqrt(g h), slower than real, and stay
bounded. Volume is exact as before (only the pull changes), every machine computes the same
integer limit from the field's cell size and step, and nothing is saved. Where every face is
shallower than the limit nothing changes: every fluid example and the drift scene give the
same bytes. A face only a little past the line (the 6 m sea at 0.25 m cells, Courant 0.51)
did hold before and now waves a little differently.

Test `a_pour_on_deep_water_in_small_cells_stays_bounded` (grid unit test) pours 240 litres
into one 0.25 m cell over 2.5, 8 and 14 m of water: without the limit 8 m grows to 9.8 m
waves; with it every depth stays under the pour's own height.

## Not done

Two ways to keep true wave speed in deep water under small cells, measured and left for a game
that needs them (two hands' tiles at 0.25 m over 4 m cells, pouring, 4 cores, whole tick mean /
p99 in ms, stepping the whole scene that many times a tick as an upper bound):

| steps a tick | 4 m deep | 8 m deep | 14 m deep |
|---|---|---|---|
| 1 (this decision) | 1.6 / 3.7 | 1.6 / 3.6 | 1.4 / 3.5 |
| 2 | 2.8 / 5.1 | 2.7 / 4.9 | 2.8 / 5.3 |
| 3 | 3.9 / 7.0 | 3.4 / 6.2 | 3.9 / 7.4 |

- Shorter steps where deep: a tile steps as often a tick as its deepest face needs (2 at 8 and
  14 m, 1 or 2 at 4 m). Stepping only the tiles costs less than the table, but each extra step
  is about one more whole tile step.
- An implicit step: true speed at any depth with no extra steps, but a large change to the
  core step.
