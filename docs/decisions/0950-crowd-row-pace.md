# 0950: A crowd row has a pace of its own

Status: accepted.

## Problem

Every row of a kind walked at the kind's speed. A game wants rows to go faster on a road, and
people to have a walk of their own, without a kind for each and without tying the speed to what
the ground costs a route: how much sooner a row arrives and how far it goes out of its way are
tuned apart.

## Decision

- `Row::pace`, times the kind's speed: 1 by default, from 0 (stands) to `MAX_PACE`, 10. It counts
  in every band and on both kinds of route. Routes do not read it.
- Set by `engine_nav::crowd::set_row_pace(world, crowd, row, pace)`, `CrowdAccess::pace` and
  `engine.crowdPace(crowd, row, pace)`; read in `row_view`, `engine.crowdRow` and `crowd_info`.
  The call reads the crowd's runtime alone, with no search for the crowd's entity and no copy of
  its component, as the other row calls do: about 15 ns.
- It is state. In `Crowd::state` a row with a pace other than 1 has a bit in its status number and
  the pace after its other fields, so a crowd that never sets one writes the same bytes and keeps
  its hash, and old scenes and saves load.
- It stays with the row through goals, targets and a stay outside the crowd, and ends when the
  row is removed.
- The walk clip needs nothing new: it plays at the row's real speed over its kind's speed, so a
  row at pace 1.5 steps 1.5 times as fast and its feet do not slide. Below 0.1 m/s a row is drawn
  in its idle clip, as before.

Rejected: speed from the cell's cost (ties the two together); a pace table by kind and ground
(a game knows which few rows changed ground, and a call for those is cheaper than a look for all).

## Limits

- A far row (band 2 and up) moves once a pass, about every half second, by the pace it has then.
- No operation sets it: an agent that tests a game sets it through the game's script.
