# 0967: A body a stream drags stays awake

Date: 2026-12-28. Status: accepted. Corrects decision 0895 (bodies resting under water sleep).

## Problem

Since 0895 the push of water no longer wakes a body it does not carry, so such a body falls
asleep by the usual rules: 2 s under 0.4 m/s. Those rules are for bodies that slow down until
they stop. One that a stream drags along its bed keeps its slow speed for ever: it was put to
sleep on its way and stopped for good, because the push on a body that lies still is steady
too. A 0.5 m box a tenth heavier than water in a stream of 0.3 m/s went 0.8 m in 15 s before
0895 and 0 m after it.

## Decision

A body under a steady force that moves faster than 5 mm/s, or turns faster than 5 mrad/s, is
on its way and kept awake. One slower than that falls asleep as 0895 says. No new setting.

The limit lies between what it must tell apart: the slowest boxes measured creep at 10 mm/s,
and the hair by which the solver moves a heap at rest is far below it, so the heap of sunk
stones and the water round it still sleep.

Rejected: lowering `PhysicsTuning`'s sleep speed, which is for every body, wet or not; keeping
every wet body awake again, which is what 0895 ended.

## Limits

A body whose speed under the push settles below 5 mm/s stops after 2 s: 1 cm it would have
gone every 2 s. A body asleep still wakes only when the push changes by 2 % of its weight.

## Results

The boxes move the same distance, to the centimetre, as before 0895, over the same 900 ticks:

| Stream, depth | Box | Before 0895 | With 0895 | Now |
|---|---|---|---|---|
| 0.3 m/s, 0.28 m | 600 kg/m3 | 1.87 m | 0 | 1.87 m |
| 0.3 m/s, 1 m | 1,100 kg/m3 | 0.82 m | 0 | 0.82 m |
| 0.5 m/s, 1 m | 1,200 kg/m3 | 0.14 m | 0 | 0.14 m |

State hashes change only in scenes where water moves a body that slowly (of the fluid
examples, `fluid-floats`). The drift scene keeps its hash.

## Tests

`crates/engine-fluid/tests/bodies.rs`: `a_slow_stream_keeps_dragging_what_lies_on_its_bed`
(fails without the change); `a_heap_of_sunk_stones_sleeps_and_so_does_the_water` still passes.
