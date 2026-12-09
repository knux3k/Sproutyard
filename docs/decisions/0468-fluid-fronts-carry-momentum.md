# 0468: Fluid fronts carry their momentum: it moves with the water, one net flow per face

Date: 2026-12-09. Status: accepted. Package PHY-13 (core: decision 0477; design: 0719).

## Context

The pipe model of PHY-5 keeps one flow per face and pushes it by the head difference, but
carries no momentum along with the water. A flood onto a dry bed ran as a short bore at
about 60% of the speed of Ritter's tenth-depth point (decision 0477). A Stelling and
Duinmeijer advection term had been tried there: the 1D dam break improved and a 2D column
collapse blew up. Building PHY-13 showed three things that matter more than the choice of
term.

## Decision

- **Momentum moves in pass B, with the water and in the same step.** After pass A has the
  new flows, each slot's pipe through face `d` keeps its flow less the share its water takes
  on, `flow * C` with the Courant number `C = flow / volume` (at most 1, so no flow ever
  grows by it); the cell that receives that water adds the same amount to its own pipe in
  the same direction. Upwind and along each pipe's own direction only, in integers; the
  amounts given and taken are one function of the same two numbers, so threads and sleep
  see the same bytes. Done in pass A from last step's flows instead (each pipe reading the
  pipe behind it), momentum reached a newly wet cell a step after its water, so it left the
  front behind, and a pipe whose cell had emptied stranded its momentum: the front was a
  blunt step at about 0.1 m with packets of water shooting ahead.
- **One net flow per face for momentum.** Two pipes of one face flowing against each other
  keep only the net flow as momentum for the next step (each side takes the smaller of the
  two off its own pipe). Counting both streams at full speed added energy: in the
  fluid-valley example the flood ran up the far end to 4.9 m, above its 3.4 m reservoir.
  Water still moves both ways in whole cm3 as before, so volume and its carry are unchanged.
- **The pipe's water is the side it flows from.** The face depth in the pull is this cell's
  while the pipe flows, else the higher side's as before. Water carried uphill by its
  momentum is held back by its own weight, not by the dry cell above it.
- **Nothing else changed.** Still-water fading, sleep, the carry per face, the out cap and
  the dissolved shares are as in 0477 and 0480. An earlier ripple in the dam break came from
  the still rule halving flows over the thin tail; with momentum moved with the water the
  tail is smooth and keeps that rule.

## Measured

- **Ritter's dam break** (h0 0.5 m, 0.1 m cells, inviscid): the tenth-depth front at 2, 3
  and 4 s ran 5.0, 7.4 and 9.7 m against 4.66, 6.99 and 9.31 (within 7%); the wave back
  into the reservoir 4.35, 6.45, 8.45 m against 4.09, 6.14, 8.19 (within 7%); the volume
  through 0.69, 1.02, 1.35 m2 against 0.66, 0.98, 1.31 (within 5%). The depth profile at 4 s
  follows Ritter's to a few millimetres over the first 6 m. The test holds all three within
  10% (it held 15% and 20% with the front only recorded).
- **Stability:** an inviscid 2D column collapse (8 x 8 cells 1 m deep in 48 x 48) never has
  a cell deeper than its start over 20,000 steps; the fluid-valley example over 20,000 ticks
  never has a surface above its 3.4 m reservoir. A pool still sleeps; every PHY-5 and PHY-8
  test passes.
- **Cost:** moving 256 x 256, 5.0 ms a tick against main's 4.4 ms on the same 4 cloud cores
  (three alternating runs each; about 12%), under the 6 ms budget. Still water unchanged.
- **Mixing:** with no counter-flowing pipes sloshing it about, dye spreads less: the river
  spill of 0480 takes 15,000 ticks instead of 10,000 for some dye to reach the sink at the
  far end, and a grid test looks for dye 12 cells back instead of 18.

## Consequences

Floods, dam breaks and spills onto dry ground now run at the right speed with a tapering
tip; a game's flood arrives when it should. The scheme is first order: sharp features
spread over a few cells, and the front tip, thinner than a tenth of the depth, runs a few
percent ahead of Ritter's. Second-order (limited) momentum was tried in pass A and was
worse; it was not tried in pass B.
