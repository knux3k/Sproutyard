# 0552: Scene changes load off the frame, with no tick until they are there

Status: accepted. Its line that the world is built on the main thread in one frame is
superseded by 0909 (built on a thread of its own); 0918 does the same in the headset loop.

## Context

A `SceneChange` (decision 0176) loaded inside `Sim::step`: the file was read, the world built
and, in a window, every model of the new scene decoded and uploaded in the frames after it,
with the new world already ticking. A scene with large assets stopped the frame that asked
for seconds, or ticked while half of it was still arriving. The change has to stay "after the
tick that asked" on every machine, or windowed and headless runs stop agreeing.

## Choice

- `Sim::hold_scene_changes(true)` makes a tick that asks for a change end before it: the
  change, that tick's adds and removals and world cells wait. The host reads the file and
  calls `Sim::finish_scene_change(text)`, which does the rest of that tick. `Sim::step` over
  a held change finishes it first, so a caller that never finishes one gets the same ticks.
  Off by default: headless runs, tests and agents load inside the step as before.
- The window loop holds changes and drives `engine_render::loading::SceneLoading`: it reads
  the file with `Jobs::later` (decision 0716, no second worker pool), hands the text over,
  then waits until a frame of the new world was prepared and the renderer has no model left
  streaming (decision 0068). Uploads stay under the per-frame budget (decision 0412). No tick
  runs meanwhile, the tick clock restarts after, and loading time is not owed.
- Every loading frame draws the scene's `LoadingCard` resource (background, optional picture,
  bar, one tip picked by the tick) over the picture, as screen UI added after extraction: it
  never enters the world or the hash. The card comes from the scene that asks.
- The scene is parsed and its world built on the main thread in one frame (the world, the
  registry and the modules' state are not shared with worker threads). Images for sprites,
  UI and environments still load in the frame that first draws them.

## Consequences

Ticks are the same whether loading took one frame or a hundred
(`engine-core/tests/scene_change.rs`); a scene with 512 MiB of model textures loads on a
software renderer with no frame over 250 ms (`engine-render/tests/scene_loading.rs`, longest
about 55 ms on a 4-core cloud machine, debug build). The headset loop still loads inside the
step.
