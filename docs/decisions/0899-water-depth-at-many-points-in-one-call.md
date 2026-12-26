# 0899: Water depth at many points in one call

Date: 2026-12-26. Status: accepted. On decisions 0719 (the fluid seam) and 0853 (the seam in
engine-sdk). Focus 3 (performance).

## Problem

Game code that asks how deep the water is at about a thousand points a tick had only
`FluidAccess::sample`, one point a call. Each call looks up the field again and makes the
point's layers with their type names, what is dissolved, the flow and the gases, then keeps
two numbers of it.

## Decision

`FluidAccess::depths(&World, &[[f32; 2]], &mut [Option<f32>]) -> usize` (in engine-sdk with
the rest of the struct; `engine_fluid::depths` also takes a field). The caller owns both
slices, nothing is allocated, and `out[i]` has the same bits as the depth `sample` gives at
`points[i]`, `None` off the field; the return is how many points lie in the field. It is the
total depth only: `sample` and `flow` stay for the surface and the flow. Like them it reads
the field with the lowest scene id.

Finding a point's cell no longer calls `floor`: a coordinate below 0 is refused before the
cast, and at 0 or more the cast cuts to the same cell. Without SSE4.1 `floor` is a library
call, and `sample` gains from it as well.

A read changes nothing, so no hash moves.

## Costs

1,100 points over a 64 x 64 field of two layers with fine tiles open, release
(`depths_at_1100_points_cost`, ignored): 77 to 81 microseconds with `sample` for each before
this change, 55 to 61 now, 18 to 21 in one call of `depths`.

Tests: `depths_at_many_points_have_the_bits_of_a_sample_at_each` (tests/depths.rs) and
engine-sdk's `game_water`.
