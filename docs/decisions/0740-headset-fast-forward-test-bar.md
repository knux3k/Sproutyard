# 0740: The headset fast-forward test measures against speed 1, not a fixed tick count

Status: accepted (2026-12-11)

## Context

`fast_forward_keeps_the_headset_rate` (decision 0357) asserted more than four ticks per frame
at speed 64. Ticks stop at the headset's 4 ms share of a frame, so how many fit depends on the
runner: a debug build on a loaded runner ran 692 ticks in 181 frames (3.8 per frame) and the
test failed on main twice, with a pass on the re-run in between. The frame-rate assertion
(display periods missed against the same run at speed 1) is the product budget and did not
cause it.

## Decision

- The "fast forward ran" assertion now needs more ticks than the speed 1 run plus one per frame.
  The speed 1 run is made on the same runtime and runner, so the bar follows the machine.
- No budget changes: the 4 ms share, the 64 speed and the display-rate assertion are as before.
