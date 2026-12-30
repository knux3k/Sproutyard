# 0908: The window loop keeps its order; ticking after submit was measured and gains nothing

Date: 2026-12-25. Status: accepted (nothing built). Focus 3 (performance). Builds on 0103
(bench overlap), 0421 (frame pacing) and 0707 (headset frame report).

## Question

Would running the next simulation tick after a frame is submitted and presented, while the
GPU draws, instead of before extract and record, overlap CPU tick time with GPU time and
shorten frames?

## Where the CPU waits today

Window loop (`crates/engine-render/src/window.rs`, `frame` and `about_to_wait`), one frame:
ticks owed (`advance`), extract, `prepare`, `get_current_texture`, record, `queue.submit`,
`present`; then `about_to_wait` sleeps or spins only under a frame cap (0421).

- `get_current_texture` waits for a free swapchain image: with `--frame-latency 2` (default)
  that is the frame two back. Measured 0.02 ms median.
- `queue.submit` and `present` do not wait on a real driver. On lavapipe `submit` holds the
  CPU for the whole frame's GPU work (40.2 ms median, p10 to p90 37.1 to 44.6, on the
  GPU-bound scene), because lavapipe runs the GPU work on CPU threads.
- No `device.poll` waits on the frame path: camera shots poll without waiting, and the
  waiting polls (`read_pixels`, probe faces, pass timers, `set_frames_in_flight`) are for
  tests, bakes and the bench.
- The loop is a cycle, so "after present" and "before the next record" are the same place:
  frame N+1's ticks already run after present N, while the GPU draws N, until
  `get_current_texture` waits. The overlap is already there. Moving the tick changes only
  which side of the frame-cap sleep it falls on. Before the sleep, the input it reads is a
  sleep older, and no frame gets shorter.

OpenXR loop (`crates/engine-openxr/src/lib.rs`, `run`): `wait_frame`, `begin`, input read for
the predicted display time, ticks, `render_eyes` (`acquire_image`, `wait_image`), `submit`,
`end`. The runtime's `wait_frame` sets the pace and releases the frame while the GPU still
draws the one before, so ticks already overlap GPU work. Ticking before `wait_frame` would
need the display time it returns (the tick count comes from it) and would give up the late
input sampling a headset depends on. Not measured: no headset or OpenXR runtime here.

## Measured

Container with 4 CPU threads, mesa lavapipe (`WGPU_BACKEND=vulkan`), release build, seed 0,
300 frames after 30 warm-up frames, two runs each, alternated. Median, with p10 to p90 in
brackets, in ms. "Prototype": the bench submits frame N, ticks N+1, then waits for the GPU
(the reorder). "Overlap": `--in-flight 2`, the window loop's model today.

CPU-heavy (`planet-crowd`, 320x180, no MSAA; tick 2.4):

| Run | Serial `--in-flight 1` | Prototype | Overlap |
| --- | --- | --- | --- |
| 1 | 9.06 [8.10, 9.87] | 5.64 [4.90, 6.67] | 4.93 [4.11, 6.08] |
| 2 | 8.54 [7.44, 9.67] | 5.78 [4.97, 6.83] | 4.93 [4.11, 5.90] |

GPU-bound (`many-lights`, 1280x720, MSAA 4; tick 0.19): serial 45.4 / 41.7, prototype
47.4 / 41.2, overlap 44.2 / 42.8, every one inside the others' spread (about 38 to 50).

Window under Xvfb, `--present immediate`, 15 s, today versus the same reorder in `frame`
(ticks after `present`). Frame time (start to present), median [p10, p90]:

| Scene | Today | Reordered |
| --- | --- | --- |
| `planet-crowd` 320x180 | 10.97 [8.66, 13.43] / 10.30 [8.51, 11.56] | 11.75 [9.14, 14.40] / 10.30 [8.44, 12.38] |
| `many-lights` 1280x720 | 40.46 [37.41, 42.35] / 40.57 [37.92, 42.68] | 40.23 [38.07, 41.70] / 40.61 [38.24, 42.45] |

Tick time was the same either way (1.8 to 2.1 and 0.2 to 0.23 ms).

Reading: the bench shows that overlap matters (serial to overlap: 43% shorter on the
CPU-heavy scene). The window loop already has it, and the reorder is slower than the overlap
it already has, because the record then waits for the GPU. In the window the two orders are
equal within the spread. Lavapipe shares the CPU between "GPU" and tick, and its `submit`
blocks, so on lavapipe no order can overlap them. A real card makes `submit` asynchronous,
which is the cycle above: the tick already runs while the GPU draws.

## Decision

- Keep the order in the window and OpenXR loops. The gain is not over 5% beyond the spread,
  and the reorder costs input latency (late-sampled input is lost under a frame cap, and in
  VR it would give up the input read for the display time).
- Determinism is not touched: nothing changed. The drift hash stays `7441258f...6558`.
- To measure CPU and GPU overlap, use `sproutyard bench --in-flight 2` against
  `--in-flight 1`. The prototype was not kept.
