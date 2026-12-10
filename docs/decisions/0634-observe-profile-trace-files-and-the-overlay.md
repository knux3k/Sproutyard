# 0634: `observe_profile`, trace files and the development overlay

Date: 2026-12-09. Status: accepted. Focuses 2 (limited context), 3 (performance), 4 (graphics).

## Context

Decision 0633 records where tick time goes. Agents need it as a short answer, people as a
timeline, and someone playing a scene as numbers on screen.

## Decision

- Operation `observe_profile` (`crates/engine-agent/src/profile.rs`, `observe` group): on a
  session, `start: true` begins a recording and `false` stops it; on a `scene` it records the
  run's `ticks`. The answer: tick average and maximum against the budget, stages with time and
  their share, the costliest systems (5, at most 12), the three slowest ticks with their three
  slowest systems and allocations, allocations per tick, the newest four hitches, the GPU time
  per pass of the session's last screenshot (screenshots taken while recording time their
  passes where the device allows), and `trace`. Under 2 KB (`output_budget`).
- Trace files in the trace-event JSON format (Perfetto, `chrome://tracing`): one complete
  event per tick and per system of at least a microsecond, in run order, plus frames on a
  second track. `--trace <file>` on `run` (headless and windowed) and `bench`, `trace` on
  `scene_run` and `observe_profile`. These keep 3,600 ticks; the newest that fit in 8 MB are
  written.
- The development overlay: F3 in a `sproutyard run` window (or `--overlay`) shows the frame
  time graph (120 frames, a line at the budget), tick time, draw calls and heap size. It is
  screen UI appended to the extracted frame, never the world, and starts a recording while
  shown. Packaged games do not offer it.
- `perf_suite` takes `profile: true` to record in its sim cases, so the cost of recording is
  measured the same way as everything else.
- The tool listing limits rise (decision 0657 asks for a record): all to 438,000, all lean to
  228,000, core to 119,500, core lean to 66,000 (measured with the weather, upgrade and crowd
  operations of decisions 0424, 0697 and 0492, the desync report of 0575, the template of 0679 and the blast of 0479 already on main). The operation lists 4,161 bytes (1,713 lean)
  after its output fields lost their notes, which the skill `sproutyard-find-slowdown` gives.
  That skill's new page `profiles.md` puts the MCP `resources/list` at 12,353 bytes with the
  crowd and desync pages, inside the 12,500 that decision 0492 also set.

## Consequences

`crates/engine-agent/tests/profile.rs` plants a slow script and checks that it is named first
on a scene run and a session, that the session's hash does not move and that trace files
parse. Frame hitches and the overlay were not seen on a real screen here (cloud container).
