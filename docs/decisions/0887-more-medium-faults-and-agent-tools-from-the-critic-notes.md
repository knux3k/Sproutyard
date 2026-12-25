# 0887: More medium faults and agent tool faults from the critic notes

Date: 2026-12-25. Status: accepted. On decisions 0161, 0345, 0478, 0496, 0509, 0551, 0668,
0883, 0884, 0886.

## Problem

Medium findings of the whole-engine critic of 2026-12-22 that 0884 and 0886 left, each with a
test that failed on the code before the fix:

| fault | test |
|---|---|
| An `async` hook's error after its first `await` vanished, and so did any rejected promise nobody handled | engine-script `tests/lifecycle.rs` `async_hooks_and_unhandled_rejections_are_reported` |
| One sound file could decode into any size (a long silence compresses to almost nothing), and every file played stayed decoded | engine-audio `clip::tests::a_file_past_the_frame_limit_is_refused_before_it_is_decoded`, `the_cache_stays_in_its_budget_and_lets_the_oldest_go` |
| A scene without `AudioMix` kept the last scene's bus volumes, mutes and ducking | engine-audio `player::tests::a_scene_without_a_mix_does_not_keep_the_last_scenes_volumes` |
| `BulkDraw.no_shadows` copies still cast into point and spot light maps | engine-render `tests/lighting.rs` `no_shadow_bulk_copies_cast_nothing_from_a_lamp` (drew on lavapipe) |
| The teleport ray left the unscaled hand on a rig with a view scale; on a round world, ground away from the top was refused | engine-xr `systems::tests::the_teleport_ray_leaves_the_scaled_hand`, `teleport_lands_on_the_side_of_a_round_world` |
| `PhysicsTuning` sleep numbers missed a body spawned as another went, or one turned dynamic; a rewind or restore then slept bodies at other ticks | engine-physics `tests/tuning.rs` `sleep_numbers_reach_bodies_that_come_without_a_count_change` |
| A velocity, force or gravity past `f32` reached the solver, and a body Rapier stopped for it froze without a word | engine-physics `tests/not_finite.rs` |
| A port report cost classes times uses times methods (100 classes: 19 s) | engine-port `tests/port.rs` `a_report_of_many_classes_does_not_multiply_its_uses` (0.2 s) |
| `port_serde` kept enum members it could not evaluate, with guessed numbers | engine-port `source::tests::enum_members_whose_value_is_unknown_are_left_out_with_those_after_them` |
| A batch step `ops_call` got past both batch rules (held session edits, no nesting) | engine-agent `tests/indexed_edits.rs` `a_batch_sees_through_ops_call` |
| `prefab_create` left its file when the scene edit was refused; `prefab_apply` left the new file | engine-agent `tests/prefabs.rs` `a_refused_scene_edit_takes_the_prefab_file_back` |
| `sfx_make` wrote over another asset's licence record | engine-agent `tests/asset_list.rs` `sfx_make_leaves_another_assets_licence_alone` |
| `observe_explain` gave "no animations" or "no script reads its action" for what it did not read | engine-agent `tests/explain.rs` `a_fact_it_cannot_read_is_unknown_not_the_cause` |
| Two claims at once in one checkout could both succeed | engine-agent `tests/safe_calls.rs` `two_claims_at_once_do_not_both_succeed` |

## Decision

- A hook that returns a Promise fails with `script.async_hook`. A rejection tracker hands
  unhandled rejections to the prelude; the jobs after each call report the first as that
  call's `script.unhandled_rejection`. A top-level one fails the file's load.
- A sound file is counted (packets walked, nothing decoded) before it is decoded whole and
  refused past `clip::MAX_DECODED_FRAMES` (2^25 frames, about 11.6 minutes at 48 kHz). The
  player's files stay within 512 MiB, the one used longest ago going first; `bank:` sounds are
  bounded by the bank and stay.
- Once the player has buses, a world without `AudioMix` is the empty mix: every bus open.
- Draw groups carry which shadow maps they cast into (all, all but lamps, none); `no_shadows`
  bulk draws are in groups of their own that no shadow pass draws.
- One `aim_ray` places the teleport aim like the hands (scaled); `teleport_point` takes the
  up direction: world +Y for a rig on its own, the body's up for one riding a body.
- `PhysicsTuning` sets the solver numbers when it changes and the sleep numbers on every
  dynamic body that lacks them, looked at each step (a comparison per dynamic body).
- `Velocity`, `AngularVelocity`, `ExternalForce`, `ExternalImpulse`, `Joint`, `GravityWell` and
  `PhysicsSettings` must hold finite numbers when read; a body Rapier quarantines gives a
  `physics_error` `physics.not_finite`.
- The port scan finds each use's method once; a skeleton reads only its own files' uses. An
  enum member with an unknown value is left out, with the members counting on from it.
- `batch_run` judges an `ops_call` step by the operation it names. `prefab_create` removes its
  file and `prefab_apply` puts the old one back when the scene edit is refused. `sfx_make`
  refuses a folder whose `asset.json` is not its own. `observe_explain` stops at a fact it
  could not read: no cause, `answer` false, that fact's value `{"unknown": why}` (no new
  output field: the tool listing is at its ceiling). `handoff_claim` creates its file only if
  absent, looks again for overlapping local claims after writing and takes its own back.

## Results that change

- Only scenes and calls that hit a fault: an async hook or an unhandled rejection is now an
  error; a scene with `PhysicsTuning` and new dynamic bodies sleeps them with its numbers; a
  teleport on a scaled rig or a round world. A riding rig on flat ground tests ground against
  the body's up, which differs from +Y by rounding. The drift hash, pinned test hashes and
  reference images are unchanged.

## Not made

- Model loader panic (render M11): already fixed by 0884.
- Scene change while minimised (render M6), crash replay pad notices: the fixes are a few
  lines in the window loop and its hooks, but no test reaches them without a window or a pad.
- XR swapchains on a failed session, eye pose flags: no OpenXR runtime in the container.
- Scene-sized render buffers (M7): needs one checked allocation path through about twenty
  call sites; not reached.
- Long runs that cannot be cancelled: several entry points and a tick limit; not reached.
- `tilemap_import` half a map: importer area, held by another thread.
- The mixer still keeps buses of earlier scenes (now open), up to 16; dropping them means
  moving voices between kira tracks. A proposal.
- UI scale and language in replays; the scene folder in snapshots: proposals (a design
  choice, and a snapshot format change).
