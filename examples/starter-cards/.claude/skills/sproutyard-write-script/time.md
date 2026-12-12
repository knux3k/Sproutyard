# Time: pause with live hands, fast forward to 64

Pause by setting `paused` in the scene's `TimeControl` resource (keep its other fields):
logic, physics and effects stop from the next tick. `scale: 0.5` is half speed.
Entities with `WhilePaused` stay alive in it: their script, animation, particles, world panel,
`Hand` and headset tracking go on, on the tick counter. A pause menu and the player's hands
get `WhilePaused`; the world stays paused.

- A live hand may grab and carry a paused object: it is put where the hand holds it, and
  physics goes on from there when the world runs again. A throw's velocity waits for that.
- Everything else in the paused world stays as it was, bit for bit (the state hash of those
  parts does not change).
- Not live in a pause: tweens, sprite frames, navigation, crowds, and other modules' logic.
  Put the work on a `WhilePaused` script if it must run.

## Fast forward

`TimeControl.scale` is the speed asked, 0.05 to 8. Add the resource
`TimeLimits { max_scale: 64 }` to allow up to 64. Every tick is the same at any speed; a
window runs only as many ticks as fit 8 ms of a frame (4 ms in a headset), so a machine that
cannot keep up runs slower instead of dropping frames.

## Reading it

- Script: `engine.time` has `tick` (the counter), `gameTick` and `gameSeconds` (time that ran
  unpaused), `paused`, `asked` (the speed in use) and `maxScale`. Never the speed reached: it
  differs between machines and would make runs differ.
- Operation `time_info` (`session` or `scene`): "tick", "game_tick", "game_seconds",
  "paused", "asked", "max_scale", and "reached", the simulated seconds per real second a
  window or headset ran over the last half second (absent in headless runs and sessions,
  which step whole ticks).
