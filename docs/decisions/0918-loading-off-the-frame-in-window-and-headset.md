# 0918: Windows and headsets keep their frames while a scene change or a save load builds

Status: accepted. Uses 0909 (worlds built off the ticking thread). Builds on 0552 (loading
off the frame), 0940 (the start card's headset layer), 0370 (the save host) and 0410 (the
tick clock).

## Problem

0909 lets the new world be built on another thread, but the loops still asked for it on their
own thread. The window built a changed-to scene in one frame after reading its file; a save
load (`SaveHost`) restored in one frame with no card; the headset loop held nothing at all and
built inside `Sim::step`, so no frame reached the runtime until the world was there, and the
whole view froze.

## Decision

- `engine_render::loading::SceneLoading` (both loops use it) has the phases `Idle`, `Building`
  and `Uploading`. A held change starts `Sim::begin_scene_change(None)`: the file is read and
  the world built on the build thread. Each frame `poll_build` commits it once it is there,
  then the models stream in as before. A restore begun by the save host shows the same card.
  The bar moves a little while the world is built, then with the uploads.
- The window draws the card as before. The loop runs no tick while a change is held, a world is
  being built, or loading is under way.
- The headset loop now holds scene changes too and drives the same `SceneLoading`. While busy
  it reads no input into the game, runs no tick and draws no eyes: each frame holds one quad
  layer with the `LoadingCard` of the world that asked (ground, picture, tip, bar), placed
  once per loading 2 m ahead of where the head looks along the floor and kept there by the
  runtime at every refresh. Around it the view is dark. Once the new world is in place, frames
  prepare it so its models stream in behind the card. When loading ends the loop resets its
  tick clock as the window does (`Pacer::reset`, no display time owed) and trims what the old
  scene drew. The hooks' `after_ticks` still runs each frame (saves, sounds).
- 0940's `CardLayer` is split into a `QuadLayer` (swapchain, images, placement, layer) and two
  cards on it: the start card and `LoadingLayer`. The loading picture is painted on the CPU
  (`engine_assets::card_image::paint_loading`, sRGB bytes from the card's linear colours) and
  drawn with the start card's pipeline (`CardPicture::from_image`); as the bar fills, only its
  rows are uploaded again (`CardPicture::write_rows`).
- Save loads: `SaveHost::hold_loads(true)` (the window's and the headset's host) reads and
  migrates the slot as before, then `Sim::begin_restore`. The answer, the `save_loaded` or
  `save_load_failed` event and the slot actions come from a later `after_step`, once the world
  is in place: the same input at the same tick as a load in place, since no tick ran between.
  A slot that cannot be read is answered at once. `SaveHost::load` (F9 in a window) still
  loads in place.
- A close while a world is being built: the build is finished, not dropped. The frames go on
  while the build runs; when the loop ends (window closed, session ended)
  `SceneLoading::finish` waits for the build, puts it in place and makes any change not yet
  begun, as a headless run would. When it returns, the build thread has ended. A close the
  game hears (a recorded action queued meanwhile) reaches the new world at the tick it was
  queued for, because the queued input is carried into the new world. Dropping the build would
  lose a change the recording and the replay make, so a replay would no longer match.
- The headset report counts `loading_frames`; `--frame-list` lists them, with no eye time.

## Consequences

- The world build no longer stops frames. What still can is the new world's first draw
  (`Renderer::prepare` making its meshes and pipelines) and its first tick: they run on the
  frame thread as before.
- Reading and migrating a save file still runs on the frame thread.
- Ticks, random state, events, hashes and recordings do not change.
- No `unsafe`.

## Measured

Debug build, a 4-core cloud machine, lavapipe (software Vulkan), a light start scene that asks
at tick 300 for `examples/round-world/whole.scene.json` (a world build of about 400 ms here).
The longest gap between frames around the change, five runs each:

- Window (Xvfb, 640 x 360): before, median 1504 ms, max 1519; after, median 1087, max 1093.
- Headset (Monado's simulated headset, eyes at 0.25 scale, no MSAA): before, median 1772 ms,
  max 1817; after, median 1248, max 1277, with 24 to 26 loading frames during the build.

What remains in both is the new world's first prepare (about 1 s on lavapipe). With a 600 ms
init and a light scene (`engine-render` `scene_loading`), the longest frame was 8 ms.

## Tests

- `engine-render` `tests/scene_loading.rs`: `frames_go_on_while_a_slow_init_builds_the_next_world`,
  `a_loop_that_ends_during_a_build_waits_for_it_and_leaves_no_thread`, and the earlier three.
- `engine-save` `tests/held_load.rs`: a held load answers at the same tick, with the same input,
  event, world and later hashes, also for a missing slot.
- `engine-cli` `tests/scene_build.rs`: `an_action_queued_during_a_build_reaches_the_new_world_at_its_tick`.
- `engine-cli` `tests/xr.rs`: `frames_go_on_while_a_scene_change_builds_on_an_openxr_runtime`
  (Monado, `SPROUTYARD_XR_RUNTIME=1`).
- `engine-assets` `the_loading_picture_has_its_ground_picture_tip_and_a_bar_that_fills`.
