# 0884: Crashes, hangs and unbounded work from the critic notes, second batch

Date: 2026-12-24. Status: accepted. On decisions 0032, 0068, 0342, 0343, 0426, 0440, 0573,
0579, 0779, 0883.

## Problem

Sixteen medium findings of the whole-engine critic of 2026-12-22, about crashes, hangs and
work without a bound. Each one now has a test that failed on the code before the fix:

| fault | test |
|---|---|
| A tile map edit that named a tile past the tileset left the bodies the failed build had already taken out in physics, with no owner | engine-tilemap `tests/tilemap.rs` `a_broken_edit_leaves_no_colliders` |
| A broken tile map was built and reported again every tick | engine-tilemap `tests/tilemap.rs` `malformed_maps_are_reported` (now steps ten times) |
| A failed path sweep was swept and reported again every tick | engine-path `tests::a_failed_sweep_is_reported_once_until_it_changes` |
| A ground store edit walked the whole square of its radius, also far past the ground (1,000 km at 8 m cells: about 6e10 steps) | engine-terrain `tests/stores.rs` `a_huge_radius_walks_only_the_ground` |
| A terrain stroke falloff wrapped in i128 for huge radii (2^32 mm divided by zero; 1,000 km turned a raise into a lowering) | engine-terrain `grid::tests::a_radius_past_the_falloffs_range_is_refused` |
| A long path with a small `step` placed every ring in memory before the vertex check | engine-path `sweep::tests::a_huge_path_is_refused_before_its_rings_are_made` |
| A tile map file with frame lengths far apart pushed animation steps until memory ended | engine-tilemap `import::tests::far_apart_frame_lengths_are_cut_before_they_are_made` |
| One NaN or infinite sample stayed in a voice's or bus's filter state and passed the limiter | engine-audio `fx::tests::a_nan_sample_leaves_the_filters_clean` |
| A looping stream over a file with no frames reopened it for ever; `synth_render` never returned | engine-synth `tests/synth.rs` `a_looping_empty_stream_ends` |
| A music stem or field sound that failed to load was read again every frame | engine-audio `tests/music_flow.rs` `a_stem_that_fails_to_load_is_not_read_every_frame` |
| A `start` that threw ran again every tick, repeating its spawns | engine-script `tests/lifecycle.rs` `a_start_that_throws_runs_once` |
| With the script heap full, a saved state the heap could not take was read as none: `start` ran again and wrote over it | engine-script `tests/lifecycle.rs` `a_full_heap_keeps_the_saved_state` |
| Messages to a switched-off entity piled up without a bound (each send rewrites the list) | engine-script `tests/inactive.rs` `an_off_entitys_inbox_is_bounded` |
| A model loader thread that stopped (a decoder panic) left its models pending, so the loading screen stayed | engine-render `renderer::models::loader_tests::a_gone_loader_answers_its_pending_models` |
| A damaged `achievements.json` made the offline platform fail at every start; a NaN stat was saved as `null` | engine-platform `tests/platform.rs` `a_damaged_platform_file_is_set_aside_and_bad_stats_are_refused` |
| Packaged `--replay` read a relative file after moving into the game folder | engine-cli `tests/replay_packaged.rs` `a_replay_named_from_another_folder_is_found` |

## Decision

- A tile map build that fails returns the body keys it took out with the error; they leave
  physics with the rest of the map. The failed map's state keeps its look and phase, so it is
  tried again only when the map, its rules or its tileset change.
- A failed sweep is recorded with the path's and recipe's change ticks, like a good one.
- A ground store edit walks only the ground's cells (the same cells as before). A terrain
  stroke radius above `grid::MAX_RADIUS_MM` (100 km) is refused, on tiled ground before any
  stroke. Up to it the falloff fits in i128 for every amount a stroke takes.
- A non-straight sweep with more rings than half the vertex limit is refused before its rings
  are placed. Tile map import counts animation steps and stops at `MAX_FRAMES`.
- `Fx` turns a non-finite input sample into 0 before its filters.
- A looping stream whose whole pass gave no frame ends.
- The player keeps a failed sound's message (at most 256 names) until a hot reload touches
  the file, the language or the sound bank changes, or file streaming is switched. Music
  loads every stem before it makes its clock and tracks.
- A first turn that throws saves its state, so `start` runs once (as in Unity) and `update`
  goes on. A turn whose saved state or timers the heap cannot take is skipped with a
  `script_error` ("out of memory: ...").
- An inbox keeps 256 messages; past it the oldest go, and the first drop per entity is logged
  (`script.inbox_full`) while the scripts run. Documented on `engine.send`.
- The model loader answers each pending model with an error once its thread is gone, and a
  panic inside a decoder fails only that model.
- `OfflinePlatform::open` sets an unparsable `achievements.json` aside as
  `achievements.json.damaged` and starts empty; `set_stat` refuses a non-finite float.
- Packaged `--replay` makes its file path absolute before it changes folder.

## Results that change

- Only scenes that hit these faults: a broken map or sweep reports once; a throwing `start`
  no longer repeats; a full inbox drops its oldest messages. No pinned hash moved; the drift
  hash is unchanged.

## Left as proposals

- `GridMap` (engine-tilemap `grid.rs`) still rebuilds a broken map every tick: its failure
  can come from a prefab that loads later, which the look does not cover; it needs the prefab
  cache's version in the look (S).
- Terrain's own failed builds (a bad image or noise, undecodable store amounts) are still
  retried every tick (S each); the critic lists them with these.
- `StreamAnchor.radius` set by a script is not checked (engine-cells; S).
- Streamed (not decoded) sounds are not checked for non-finite samples before the mix; the
  `Fx` stage catches them, kira's reverb only after it.
- The inbox drop is logged once per run, not once per fill: the note is not saved.
