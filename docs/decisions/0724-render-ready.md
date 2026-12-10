# 0724: RenderReady lists what to make ready with the first frame

Status: accepted

## Problem

After decision 0722, a game measured two hitches left in play, both on the first draw of
something that is not in the scene's first frame.

1. Its first animal with a skinned game mesh arrived after loading. The deforming lit pipeline
   (`pbr skinned`) was compiled in that frame. Warm-up (decision 0412) makes deforming
   variants only for loaded models that have deforming parts, and the scene had none at load.
2. Its first menu open loaded the menu's icons from disk while recording. On a cold file
   cache this took 56 ms.

The renderer cannot foresee either, because nothing in the first frame names them.

## Decision

- New resource `RenderReady` (`engine_core::ready`), presentation only, which follows the
  `UiFontsReady` pattern (decision 0713):
  - `images`: sprite and UI images that are loaded while a frame is prepared, from the first
    frame onwards, so a name added later loads in the frame it is listed.
  - `skinned`: the deforming pipelines of the plain material and its see-through form are
    warmed with the other variants for every target in use.
- Test `render_ready_loads_images_and_skinned_pipelines_with_the_first_frame` in
  `warm_up.rs`. Without the flag, the test's skinned draw makes the same late
  `pbr skinned` pipeline the game measured.

## Consequences

A scene that lists images pays their load at its start, and one that sets `skinned` compiles
two to four more pipelines there. Both happen under whatever loading cover the game shows.
