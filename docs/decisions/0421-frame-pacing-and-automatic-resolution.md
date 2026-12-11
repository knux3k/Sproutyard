# 0421: Frame pacing and automatic resolution

Date: 2026-12-11. Status: accepted. Focuses 3 (performance), 2 (AI-first). Roadmap package
FRM-8.

## Context

A player could already choose a sync mode and a frame cap (`sync`, `frame_cap`, decision
0610), but the cap was a few lines inside the window loop: it did nothing with vsync, it
slept on the OS timer alone (which wakes late by a part of a millisecond), and after a frame
that overran it delayed the next one by half a period. When a scene got heavier than the
machine the frame rate dropped, because `RenderScale` (decision 0081) is set by hand. And
`missed_refreshes` only counts with vsync, so a capped run had no count of late frames.

The window loop does not know how long the GPU took. It knows when a frame started and when
its present call came back. With vsync that time is a whole number of refreshes, so a frame
that needs 10 ms and one that needs 16 ms look the same at 60 Hz.

## Options

1. Steer the scale from GPU pass times. `pass_timer.rs` reads timestamps by blocking on the
   device; it is a benchmark tool, and timestamp queries are missing on some adapters.
2. Steer from the frame time the loop already has, as a controller that tries and backs off:
   lower the scale when frames run late, try one step up after a quiet stretch, and wait
   longer before the next try each time a try fails.
3. Draw into a part of fixed images instead of resizing them at each step.
4. Add an `adaptive` sync mode (late frames tear instead of waiting a refresh).

## Decision

Option 2, in one new file, `crates/engine-render/src/frame_pacing.rs`. The window loop holds
one `FramePacing` and makes a small call to it at each point (display known, frame
extracted, frame presented, about to wait, window hidden). `scale.rs` is unchanged: the
factor multiplies the extracted frame's `ScaleSettings`, so the scale code needed no new
path.

- **Cap.** `FrameCap` keeps a schedule of frame starts one period apart, so the spacing
  does not drift with how long a frame took. After a frame that overran, the next starts at
  once and the schedule restarts there. The loop sleeps until 1 ms before a start and spins
  the rest; with vsync it does not spin, the display spaces the frames. With vsync the cap
  now acts when it is below 95% of the display's rate (a 30 cap on a 60 Hz display); at or
  above that it is left to the display, since two clocks that nearly agree would drift past
  each other.
- **Automatic scale.** Player settings `auto_scale` (off by default), `auto_scale.min`
  (0.5 to 1, default 0.6), `auto_scale.max` (1 to 2, default 1) and `auto_scale.fps` (0 =
  the cap, else the display's rate, else 60). The factor moves in steps of 0.05 and
  multiplies the scene's own scale. It goes down a step when two frames of a window of six
  run over, or the window's mean without its longest frame is over the target, or single
  late frames keep coming. It goes up a step after four quiet windows; a try that fails
  doubles the wait before the next, up to sixteen times, and a load that falls resets it.
  With vsync "over" means half a refresh past the target, and the target is the nearest
  whole count of refreshes.
- **Late frames.** `late_frames` in the frame statistics counts frames shown more than 1.5
  target frame times after the one before, with any sync mode; `late_target_ms` says which
  target; `auto_scale` reports the bounds, the scale now, the lowest it reached and the
  number of steps.
- **Not taken.** Option 1: no blocking reads in a game's frame, and a controller that
  needs a feature some adapters lack would need the second one anyway. Option 3 is a
  renderer change across every pass that samples the internal images; a step resizes them
  as a window resize does. Option 4 is a present mode some surfaces lack and a fourth value
  of a shipped setting; nothing here needs it.

The supplied-clock tests (`crates/engine-render/tests/frame_pacing.rs`) show the done-when:
under a load that changes six times the scale is never more than one step from the best
one once it has settled, with free-running and with 60 Hz vsync frame times and over four
seeds each; capped frames at 30, 60, 144 and 240 per second start within 0.5 ms of their
slots when every sleep wakes up to 0.9 ms late, and not without the spin. The settings test
reads the keys back through a second `HostSettings` on the same file.

## Consequences

- Focus 3: a capped run is evenly spaced, and a scene too heavy for the machine loses
  sharpness in steps instead of frames. Focus 2: an agent reads `late_frames` and
  `auto_scale` from `--frame-stats` and can tell "at the lower bound and still late" from
  "settled".
- A cap now changes a vsync run when it is below the display's rate; before, it was ignored
  there. A capped run without vsync spins up to 1 ms of each frame on one core.
- With vsync the controller cannot see headroom. After a load falls, the next try up can be
  384 frames away (6.4 s at 60 Hz) when earlier tries failed, and a scale that would hold
  is found by trying it, which can cost a late frame or two per try.
- The loop cannot tell a slow CPU frame from a slow GPU frame: a scene that is late because
  of scripts or physics drives the scale to its lower bound without helping. `auto_scale`
  in the statistics shows it (`lowest` at `min`, `late_frames` still rising).
- Each step reallocates the internal images, as a resize does.
- The keys are read when the window opens, like the other window keys (decision 0610). A
  change while playing waits for the window-loop hook of UI-6.
- Follow-up worth a package when hardware numbers exist: non-blocking GPU timestamps as a
  second input, so the scale can go up without a try and leave a CPU-bound scene alone.
