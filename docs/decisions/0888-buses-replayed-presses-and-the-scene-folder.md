# 0888: Silent buses go, recorded presses name their item, saves hold the scene folder

Date: 2026-12-25. Status: accepted. On decisions 0496, 0525, 0534, 0567, 0623, 0643, 0887.

## Problem

Three proposals that 0887 left, each a change of format or behaviour:

| fault | test (failed on the code before) |
|---|---|
| Each scene's mix added buses and nothing took them away: buses of different names piled up to 16, then new ones were left out | engine-audio `player::tests::scene_changes_with_other_mixes_keep_the_bus_count_bounded`, `a_sound_playing_through_a_scene_change_keeps_playing_on_the_right_bus` |
| A recorded screen press is a place on the node; a longer language moved the buttons, so a replay pressed another one | engine-ui3d `tests/replay_item.rs` `a_replay_in_another_language_presses_the_recorded_item` |
| Snapshots and checkpoints did not hold the scene folder: after a change into another folder, a restore in a fresh process, or a rewind across the change, read relative files from the wrong folder | engine-core `tests/scene_folder.rs` `a_restore_in_a_fresh_simulation_finds_files_next_to_the_saved_scene`, `a_rewind_across_a_scene_change_goes_back_to_the_old_folder`; engine-save `tests/scene_folder.rs` `a_save_loaded_by_a_fresh_process_finds_files_next_to_the_saved_scene` |

Old files, tested to load as before (they passed before and after): engine-ui3d
`an_old_recording_presses_at_the_recorded_place` (fixture
`tests/fixtures/press-without-item.inputs.json`), engine-core
`a_snapshot_without_a_folder_restores_in_the_start_folder`, engine-save
`a_save_from_before_loads_as_before` (fixture `tests/fixtures/taken-in-b-before-0888.msave`,
state hash pinned), and the frozen `save.v1.msave` and `save.v2.msave`.

## Who chose

The coordinator of the review chose these options (the recommended one of each pair in the
review's list of choices), not the owner. The engine's build choices are left to the agents;
each is undone as below if the owner prefers the other option.

## Decision

- **Buses.** When the mix changes, a bus it does not name is stale: it takes no new sound, its
  voices move to `master` (a sounding one fades out and the ranking starts it again there
  where its clock is, as a silenced voice wakes), and once it has gone `DROP_AFTER` (0.25 s)
  without a voice, a piece of music or a bus under it, it is dropped and the others are
  renumbered. Music keeps its bus until it stops: its stems share one clock and cannot start
  again mid-piece in step.
- **Presses.** With a press on a screen panel the window sends `ui.screen.item`: the index of
  the item under it plus 1 (0 for none), found by the ui3d module's `ScreenItemAt` hook with the
  widget tick's own lookup. On the press tick, when the recorded point is not on that item, the
  widget tick shifts it to the nearest point inside the item and keeps the shift until the
  release tick, so drags and releases stay on it. A recording without the action presses at
  the recorded place. World pointers (rays, hands) still record poses: not changed.
- **Scene folder.** A snapshot (`save_state`, `capture_state`) names the scene folder relative
  to the start folder, the folder the simulation was first loaded from, under the key
  `core.scene_folder` of its module bytes (`engine_core::module::SCENE_FOLDER`; no new field,
  so every place that builds a `SimSnapshot` keeps compiling), only when the two differ. A
  restore builds the world in the named folder, else in the start folder. A checkpoint keeps
  its folder; a rewind goes back to it. A save that names a folder is container format 3
  (`FORMAT_FOLDER`), the folder in the header's `scene_folder`; formats 1 and 2 name none and
  load in the start folder, which is what a fresh process did before. Saves taken in the
  start folder keep format 1 or 2 and their bytes. A game save migration keeps the folder.

## Results that change

- Bus lists (`audio_render`, `buses()`) no longer keep earlier scenes' buses past a quarter of
  a second of silence.
- New recordings of presses on screen panels hold `ui.screen.item` events, and the action is
  in `ActionState`, so such a run hashes differently from the same presses fed without it.
  Runs without screen panels, and recordings fed directly, are as before.
- A save restored in-process while in another folder now uses the folder it was taken in (or
  the start folder), not the running one.
- The drift hash, pinned state hashes and reference images are unchanged.

## Undo before a release

- Buses: revert commit `70fb017` (`crates/engine-audio/src/mixer.rs`, `player.rs`). Nothing is
  written to a file, so replays and saves are not touched.
- Presses: revert commit `2bbb554` (`engine-core/src/ui_screen.rs`,
  `engine-render/src/screen_pointer.rs`, `engine-ui3d/src/{module,runtime,screen}.rs` and the
  new test and fixture). Recordings made in between keep their `ui.screen.item` events; the
  reverted engine sets it as an action nothing reads, so they press at the recorded place.
  Their state hashes match the recorded run's where no press was shifted onto its item.
- Scene folder: revert commit `3ea73b4` (`engine-core/src/{module,sim}.rs`,
  `engine-save/src/{format,lib}.rs`, `engine-agent/src/docs.rs`, the tests and fixtures), then
  regenerate `docs/ai/reference/`. The frozen `save.v3.msave` and its manifest row must stay
  only if format 3 stays: the frozen fixtures are append-only, so reverting the format means
  writing an exempt row that says no build reads it. Saves of format 3 written in between are
  refused by the reverted engine (`save.format`, newer than 2); a save in the start folder was
  written as format 1 or 2 and still loads. In-memory snapshots carry the folder as module
  bytes no module reads: ignored.

## Not made

- `engine-net` late joins: `decode_snapshot` keeps module bytes only for running module
  names, so a joiner drops `core.scene_folder` and restores in its start folder, as before.
  Listing the key there is one line in a crate another thread holds.
- UI scale: screen panels are fitted to their node, so the scale alone did not move items in
  the cases tried; the item rule covers it the same way. World canvases pressed by rays are not
  covered (no item is recorded for world pointers).
- Slot drags (`drag_pass`) read the screen pointer as recorded.
