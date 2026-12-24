# 0886: The last small medium faults from the critic notes

Date: 2026-12-24. Status: accepted. On decisions 0032, 0286, 0342, 0367, 0401, 0412, 0447,
0463, 0517, 0528, 0885.

## Problem

Medium findings of the whole-engine critic of 2026-12-22, each small, each with a test that
failed on the code before the fix:

| fault | test |
|---|---|
| Contact and hand events of the last tick were lost when a snapshot was restored into a fresh process (`onCollisionEnter`, `onTriggerEnter`, hand `onMessage` never ran) | engine-script `tests/carry.rs` `contact_and_hand_events_survive_a_fresh_restore` |
| Every `{c:entity.Component.field}` token and `UiBind` field walked all entities | engine-core `fields::tests::repeated_lookups_do_not_walk_every_entity` (108 s before, 0.07 s after) |
| `MaterialTextures` kept a `game:` image's old picture after a resize and its "not stored yet" error forever; hot reload did not drop them | engine-render `tests/surfaces.rs` `a_game_image_surface_follows_store_and_resize` |
| Shots were planned for `MAX_VIEWS - 2` views, so split screen dropped some undrawn | engine-render `camera_views::tests::room_for_shots_leaves_every_split_screen_view` |
| Debug views kept depth of field and the tone curve, so the HDR path hid their overlay | engine-render `debug_view::tests::strip_leaves_nothing_that_needs_the_hdr_target` |
| Warm-up missed the HDR variants with depth of field or a non-filmic curve and no bloom | engine-render `tests/warm_up.rs` `depth_of_field_or_a_tone_curve_warms_the_hdr_variants_too` |
| Skipping a timeline wrote state tracks in file order, so two tweens of one field could end unlike playing | engine-timeline `tests/skip_order.rs` `a_skip_ends_where_playing_ends` |
| 16-bit and float glTF textures came out white | engine-assets `tests::sixteen_bit_and_float_gltf_images_keep_their_colours` |
| PNG decoding had no pixel limit before allocating | engine-assets `tests::a_png_over_the_pixel_limit_is_refused_before_it_is_allocated` |
| `JobSchedule` ran on switched-off entities | engine-jobs-ts `tests/off.rs` `a_switched_off_schedule_does_not_run` |
| The weapons kit left its shot pool behind with a destroyed holder | engine-script `tests/kit_weapons.rs` `a_destroyed_holder_takes_its_shot_pool_with_it` |
| An object held by a deleted hand could never be picked up again | engine-hands `tests::what_a_deleted_hand_held_is_let_go_or_passed_to_the_other_hand` |
| A hand on a scaled viewer dropped what trailed by its unscaled reach | engine-hands `tests::a_hand_on_a_scaled_viewer_keeps_what_trails_within_its_scaled_reach` |
| `package.exclude` could not exclude a link, though the error says to | engine-package `files::tests::an_excluded_link_or_folder_of_links_is_not_refused` |

## Decision

- The script module's snapshot bytes carry the last tick's `collision_*` and `hand_*` events
  beside the listened ones (0367); contacts and hand mail read them through `events_of`.
- `fields::find` remembers where each `<entity>` part was found (`FoundEntities`, per world,
  at most 1024, never saved), checked on each use. A name shared by several entities keeps
  the one found first.
- `Surfaces::forget` drops textures and bind groups of a dropped or resized `game:` image and
  of files changed on disk; failed `game:` textures and the groups made without them are
  tried again once the image is stored.
- `ShotDraws::plan` takes the room left after the frame's own views
  (`CameraViews::shot_room`; eyes in the headset loop); the rest wait for the next frame.
- `DebugView::strip` clears depth of field and sets the filmic curve.
- Warm-up asks `post_chain::wants_hdr`, the same test as `PostPlan::hdr`, and looks at the
  models again after any upload (a serial), not a cache size.
- A skip writes state tracks by end time, then file order. Playing is unchanged.
- glTF 16-bit samples keep their high byte, floats clamp to 0..1, two channels are grey and
  alpha; PNG paths check `MAX_PIXELS` after reading the header.
- `run_schedules` skips entities with `Off`.
- The weapons kit gains `dispose(self)`, called from `onDestroy` (`weapon_body.ts` does).
- The hands module lets go of objects whose hand entity is gone (a second hand takes over);
  reach, the drop distance and strain use the viewer's scale (`world_reach`), gestures too.
- Package excludes apply while walking: an excluded link is skipped, a folder named by
  `<glob>/**` is not walked.

## Results that change

- Only scenes that hit a fault: a restore right after a contact, a timeline skip over two
  tweens of one field, a schedule on an off entity, a destroyed weapon holder, a deleted or
  scaled hand. The drift hash, pinned test hashes and reference images are unchanged.

## Not made

- Metal highlight NaN through bloom (render M8): a white surface of emissive 1e6 under bloom
  drew right on lavapipe, so no failing test; not changed.
- Not reached: model loader panic (render M11), decoded sound limit (M), port scan cost,
  `port_serde` guesses, teleport with view scale and on round worlds, eye pose flags, agent
  findings (`ops_call` batch rules, `prefab_create` file, `sfx_make` licence, crash replay
  notices, `observe_explain`).
- The glTF two-channel 8-bit case is still read as red and green (grey and alpha would change
  how such models draw); a proposal.

## Scenario events counted as they happen

0885 made an `at_most` event check fail once the capped event log had dropped events, since
the count was unknown. That failed `kit-spawners.test.json`, a 10,005-tick run. Scenarios now
count matching events after every tick (`Tally` in `scenario.rs`), so the count is exact
whatever the log keeps; it is unknown only if one tick makes more events than the log holds.
The exact count showed the kit test was wrong: both of its spawners finish, so there are two
`spawner.done` events, and the old check passed only because the log had dropped the first.
The test now expects one per spawner. Test: `scenarios_that_cannot_fail_are_not_passed`.
