# 0707: The headset report counts late frames and can list every frame

Date: 2026-12-03. Status: accepted.

## Context

`marionette xr --json` ended with the average, middle, 99th percentile and worst of two
times: the CPU time of drawing both eyes and the time between frames. A worn-headset check
needs two more things to judge a 90 Hz budget: how many frames the runtime had to show late,
and the frames themselves, so that loading frames at the start can be left out and a single
slow frame can be found. Graphics card time in a headset is XR-2's (it changes the GPU set-up).

## Decision

- Each `xrWaitFrame` gives the time the runtime predicts the frame will be shown and its
  display period. When that time moves by two or more periods since the previous frame, the
  runtime skipped a display slot because the app was late. The report gets
  `display_period_ms` (the middle period), `frames_late` (frames that skipped one or more
  slots) and `display_periods_missed` (the slots skipped in all). Frames after the exit was
  requested are not counted. `periods_advanced` is public and unit tested.
- `--frame-list` (`XrOptions::frame_list`) adds `frame_list`: one `[interval_ms,
  render_cpu_ms, display_periods]` per frame (`null` where a frame has no interval or was not
  drawn), at most `FRAME_LIST_MAX` frames (131,072, about 25 minutes at 90 Hz), with
  `frames_unlisted` counting the rest. Off by default, so the usual report stays small.

## Rejected

| Option | Why not |
| --- | --- |
| A runtime's own dropped-frame counter | Not part of core OpenXR; each runtime has its own. The predicted display time is in every runtime. |
| Judging lateness from the time between frames | That time includes the wait inside `xrWaitFrame`, which the runtime sets; it jitters around the period and cannot tell a missed slot from a late wake. |
| GPU timestamps in the same change | Needs the timestamp feature on the device the runtime asks for: belongs with XR-2's GPU work. |

## Cost

Two integers and a comparison per frame. With `--frame-list`, about 30 bytes of JSON per frame.
