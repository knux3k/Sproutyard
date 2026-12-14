# 0591: Touch as recorded input, with tap, drag and pinch

Date: 2026-12-14. Status: accepted. Package PLT-3 (cloud part). Focuses 1, 2, 3.

## Decision

- Fingers arrive as directly set actions, recorded and hashed like the pointer (decision
  0512): `touch.count`, `touch.0.x/y` and `touch.1.x/y` (the two oldest fingers, 0 to 1 across
  and down the view), `touch.tap` (1 on the tick a tap ends, 0 the next) with `touch.tap.x/y`,
  `touch.drag` (one finger down and moved past the tap distance) and `touch.pinch` (the two
  oldest fingers' distance over their distance when the second landed; 0 without two).
- The host recognises the gestures with `engine_core::touch::Gestures`, plain code over a fixed
  array of ten contacts: a tap is under 18 ticks (0.3 s at 60 a second), moves less than 3% of
  the view's shorter side and has no other finger down. Thresholds count ticks, not wall time,
  so the same contacts at the same ticks give the same actions. Only changed values are sent,
  starting from what `touch::read` gives with nothing set, so recordings hold changes only.
- Scripts read them with `engine.action(..)`: no new script call, so the script surface and
  its listing stay as they are. Skill page `sproutyard-write-script/touch.md` lists them.
- The web page (decision 0589) feeds `touchstart/move/end/cancel` through `Game.touch`, with
  `touch-action: none` on the canvas and passive listeners, so the browser still turns a tap
  into mouse events and a tap presses a `UiButton` through the mouse path. The page also
  calls `Game.resume` when it is shown again, so time spent hidden is not caught up: the
  lifecycle part a page can have.
- An Android activity host (PLT-3's native target) will feed the same `Gestures` from its
  motion events; its glue is foreign calls and waits for the owner's review.

## Rejected

- Gestures recognised in the simulation from raw contacts: the raw contacts would have to be
  recorded per finger per move, a much larger recording, and every game would pay for the
  recogniser each tick.
- Touch as a second pointer (`pointer.*`): a pinch and a drag need two positions and a count.
