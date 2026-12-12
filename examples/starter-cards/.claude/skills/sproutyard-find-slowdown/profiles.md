# Profiles, trace files and the overlay

Decisions 0633 and 0634. Profiling is off until asked and changes no state hash.

## `observe_profile`

- Scene run: `{"scene": "scenes/main.scene.json", "ticks": 600}` records those ticks.
- Session: `{"session": "s1", "start": true}`, step, then `{"session": "s1"}` to read;
  `"start": false` stops (what was recorded stays readable). `ring` (600, at most 3,600)
  is how many ticks are kept; `from_tick` and `to_tick` pick a range; `top` lists more
  systems (5, at most 12); `budget_ms` sets the tick budget (default the tick length).

Answer fields:

- `stages`: ms per tick and share for `input`, `script`, `logic`, `physics`, `effects`,
  `end`, `after` (the simulation's own work after the systems: scene change, compose, world
  cells) and `other` (systems in no stage). Script and physics shares are these rows.
- `top_systems`: `name`, `ms_avg`, `ms_max`, `share`. A name is `module:stage#n`: the
  module that added the system (`core` for built-ins, `script` for game scripts), its stage
  and its place among that module's systems of that stage in run order. The same name means
  the same system in every answer of a build.
- `worst_ticks`: the three slowest ticks with their `allocs` and three slowest systems.
- `allocs_per_tick`: average and maximum (only in binaries that count allocations: the CLI
  and the MCP server).
- `hitches`: the newest four ticks (or window frames) longer than twice their budget.
- `render_passes`: GPU ms per pass of the session's last `observe_screenshot` taken while
  recording, where the device can time passes.

Then: a `script:script#n` system on top means scripts (`observe_stats` with `scripts`
names the file); `physics:*` means bodies or shapes; `after` means scene loads or cells.

## Trace files

`sproutyard run <scene> --headless --ticks 600 --trace trace.json`, the same on a window
run, `sproutyard bench <scene> --trace trace.json`, or `trace` on `scene_run` and
`observe_profile`. The file is trace-event JSON: open it in Perfetto (ui.perfetto.dev) or
`chrome://tracing`. Ticks on one track (each system an event of at least 1 us), window and
bench frames on a second. At most 8 MB: the newest ticks that fit.

## The overlay

In a `sproutyard run` window, F3 shows a frame time graph (the yellow line is one 60 Hz
frame), tick time, draw calls and heap size; `--overlay` starts with it shown. Packaged
games have no overlay. It never appears in screenshots or hashes.

## Cost

`perf_suite` with `"profile": true` records in every sim case: compare its report with
one made without it (`perf_compare`).

## Windowed play feel

`sproutyard run <scene> --seconds 10 --mute --frame-stats frames.json` prints pacing under
`frames`: `interval` (16.7 ms at 60 Hz vsync), `missed_refreshes`, `late_frames` (shown
over 1.5 times `late_target_ms`, the cap's or the display's frame time, after the one
before), `auto_scale` (the player's automatic render scale: `scale`, `lowest`, `steps`;
many steps on a steady scene mean it sits at an edge), `input_latency` (event to
present; the display adds about `frame_latency` refreshes), `ticks_per_frame` (outside `1`
at refresh = tick rate is judder). Lower latency: `--frame-latency 1`; no vsync: `--present
mailbox` or `--present immediate --fps-cap 240`; `--fullscreen`, `--grab-cursor`,
`--keep-escape`. Compare on one display.
