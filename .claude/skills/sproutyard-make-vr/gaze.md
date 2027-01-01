# Eye gaze: show something, or let the eyes make a choice

Eye data is private, so it never becomes game state (decision 0990): not in actions,
recordings, saves, the state hash, logs or the network. Only a game's own Rust binary gets
it, in one function called each headset frame. Scripts and systems never see it.

```rust
use engine_sdk::{CellPoint, Engine, GazeFn, GazeStatus, RayFilter, raycast};

fn looks() -> GazeFn {
    let mut rested = (0, 0); // (entity id, frames): the function keeps its own memory
    Box::new(move |world, gaze, out| {
        if gaze.status != GazeStatus::Tracked {
            rested = (0, 0);
            out.show(0, [0.0; 4]); // clear what was shown
            return;
        }
        let from = CellPoint::zero(gaze.world_origin);
        let hit = raycast(world, from, gaze.world_direction, 20.0, RayFilter::default());
        let id = hit.and_then(|h| u32::try_from(h.entity).ok()).unwrap_or(0);
        rested = if id == rested.0 { (id, rested.1 + 1) } else { (id, 0) };
        out.show(0, [id as f32, rested.1 as f32, 0.0, 0.0]); // game_frame.values[0] in WGSL
        if id != 0 && rested.1 == 45 {
            out.choose("look_target", id); // an ordinary action, pressed for one tick
        }
    })
}
let engine = Engine::builder().eye_gaze(looks).build()?; // feature `xr`
```

- `gaze.status`: Tracked; Lost (blink, poor reading, the runtime's menu is open);
  NotGiven (no eye tracker, sharing off or permission withheld: OpenXR reports them alike);
  Off (the player's setting); NotOffered (the runtime has no eye gaze). The ray is zeros
  unless Tracked.
- `out.show(slot, [x, y, z, w])` sets a value your WGSL reads; `out.choose(action, n)` takes
  whole numbers up to 16777216, 8 actions a tick. Scripts read `engine.action("look_target")`.
  A choice is recorded and sent, so choose things, never positions.

## Ask the player

It is off until the player turns on the setting `xr.eye_gaze`: a `UiButton` with
`SettingButton {key: "xr.eye_gaze", value: "true"}`, and one for `false`. Say in plain words
what it is for and that it is neither stored nor sent. Show `{setting:xr.eye_gaze.status}`:
`on`, `off`, `not_given`, `not_offered`. Always leave a way to play without it. Steam Link has
its own switch for sharing eye tracking with other apps on the PC.

## Test

- `<game> xr <scene> --settings on.json --gaze eyes.gaze.json`: scripted eyes in a headset or
  the simulated one, `{"format": "sproutyard.gaze", "version": 1, "gaze": [{"tick": 10,
  "status": "tracked", "origin": [0, 1.6, 0], "direction": [0, 0, -1]}, {"tick": 90,
  "status": "lost"}]}` (play space; a step holds until the next).
- Without a headset: `GazeWatch::new(looks)`, then per frame `watch.frame(&mut sim.world,
  &script.at(tick), tick)` and queue the events it returns.
- `xr --probe` says `eye_gaze` when the runtime offers it; a run's report says how far it got.
