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

- The "fast forward ran" assertion now needs more than one tick per frame. A first change
  (more ticks than the speed 1 run plus one per frame, pull request 391) still failed on main
  (1007 ticks against 847 plus 181): at a slow frame interval speed 1 owes about 5 ticks per
  frame, and the share lets fast forward run about as many, or fewer on a slower runner. No tick
  count compared with speed 1 holds on every machine, and fewer ticks than speed 1 owes is the
  share working. The share itself is tested without a clock in `engine-core`
  (`limits_raise_the_cap_and_the_share_stops_only_fast_forward`).
- No budget changes: the 4 ms share, the 64 speed and the display-rate assertion are as before.
