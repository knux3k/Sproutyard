# 0919: A new world comes in a few milliseconds a frame, and save files are read off the frame

Status: accepted. Builds on 0918 (loading off the frame in windows and headsets), 0909 (worlds
built off the ticking thread), 0412 (warm-up and late pipelines) and 0370 (the save host).
Fits 0904 (warm-up on several threads), which is not needed for it.

## Problem

After 0918 the world is built off the frame, but its first `Renderer::prepare` still ran in
one frame: every mesh and texture upload and every pipeline the world can need. Measured in a
release build (lavapipe, 4 cores), the first prepare of a large round world took about 890 ms:
a game shader's module and five pipelines about 690 ms, a lit variant pipeline about 165 ms,
the world's commit about 1.5 ms, game meshes about 1 ms, everything else (textures,
environment, probes, light grid, decals, recording) under 0.5 ms each. Each pipeline is
about 165 ms of driver compile on lavapipe. A save load also read and migrated its file on
the frame thread, and F9 loaded in place.

## Decision

- `Renderer::prepare_step(frame) -> (diagnostics, left)` runs the same prepare under a clock
  (`STEP_BUDGET`, 4 ms by default, `Renderer::set_step_budget`). Each unit (a game mesh
  upload, a texture load, one module or pipeline of a game shader, one form of a stored game
  shader, one warm-up variant) asks whether the budget is spent; once it is, the rest wait.
  The caches are the cursor, so the next step starts where this one stopped. One unit always
  goes per step that starts any. `left` counts what waits; a frame with none left and no model decoding is
  complete. A whole `prepare` after a step finishes what the step began.
- The clock sees the CPU only, and an upload is mostly GPU work. A step that did work ends with
  a fence; while the GPU has not passed it the next steps start no unit and take no streamed
  model, and the frame is complete only once the last one has passed (`GpuFence`, given up
  after 5 s). Without this the uploads piled up and the first drawn frame waited for them all:
  12.8 s for 500 MB of textures on Windows' software adapter in a debug build, 528 ms on
  lavapipe, now 26 to 35 ms there.
- A pipeline compile cannot be cut, so during a step the next pipeline is handed to one
  worker thread (`sproutyard-pipelines`, owned by the `Renderer`, joined on drop; one job and
  one result in flight). The frame goes on with uploads and the card; a later step takes the
  pipeline back. The pipeline caches are shared handles (`Arc`) for this. Jobs go out in the
  order a frame without steps makes them, so the same pipelines end in the same slots.
  Pipelines made in steps or on the worker count as warm-up, never late. On the web there is
  no worker: one pipeline per frame.
- `SceneLoading` gains a `Ready` phase: once a step left nothing, one frame draws the world
  under the card (in a window), then the card goes, so the first picture a player sees is
  complete. `SceneLoading::prepared(left)` takes the step's count; `draw_world()` says whether
  a frame may draw the world. Every card frame submits, so queued uploads do not pile up into
  one frame. The window draws the card as one CPU-painted picture (as the headset does), and
  the card font is read once per process.
- Save loads: `Sim::begin_restore_read(read)` runs a closure on the build thread that reads
  and migrates the slot (`engine_save::RestoreFor`, the owned plan) and builds the world.
  `SaveHost::hold_loads(true)` uses it, and `SaveHost::load` (F9) goes the same way when held.
  The answer and the events come from a later `after_step`, as in 0918: same input, same tick.
  A missing slot is answered later with the same failure; a slot name that cannot be a file
  is answered at once. No save is written while a load is built. Device input that arrives
  while a held load builds waits (at most 256 events) and is fed after the answer.

## How 0904 fits

0904 builds a fixed list of warm-up items on several scoped threads, and names
`Renderer::warming()` as the seam for a host that draws a loading view instead of waiting; it
says long-lived workers would need the caches behind `Arc`. This change is that host and those
owned handles: the warm-up list here (`WarmItem`) is the order jobs go to the worker, and the
jobs (`ahead::Job`) carry `Arc` makers. With 0904, the one worker becomes its pool, each
taking the next job; `prepare_step`'s `left` is its `warming()`. Neither needs the other.

## Measured

Release, lavapipe, 4 cores, a change at tick 300 from a small scene; the longest gap between
frames after the first frame, five runs each (median / max, ms). Before is 0918.

| Loop, scene | Before | After |
| --- | --- | --- |
| Window, heavy round world | 920 / 939 | 41 / 43 |
| Window, light glTF level | 191 / 201 | 21 / 22 |
| Simulated headset, heavy | 905 / 1090 | 46 / 57 |
| Simulated headset, light | 231 / 276 | 44 / 45 |

Late pipelines went from 5 (heavy) and 1 (light) to 0. After the change, every card frame is
under 8 ms in a window. The gaps left over 11.1 ms are the new world's first drawn frames,
where lavapipe rasterises on the CPU (a light world's first frame 19 ms, its next ones 6 to
9 ms; the heavy world draws at 20 to 32 ms every frame on lavapipe), and in the headset the
first eye frames after loading with the simulated runtime. They are to be measured on a real
GPU.

On a mid-range desktop card (window, release, 2026-12-26), with shaders already cached, the
longest gap went from 47 to 50 ms before to 33 ms after for the heavy world, and stayed at 33 ms
for the light one. Late pipelines went from 5 and 1 to 0. Starting the test makes a 33 ms gap by
itself, so a change's own gap may be shorter, and "under 11.1 ms" is not shown. A first load with
an empty shader cache took 1,724 ms before; there is no fair number after.

Measured again on that card on 2027-01-01, start-up left out, six runs each, the longest gap of
the change: heavy 1,604 to 1,631 ms before and 11.6 to 19.5 after; light 513 to 545 before and
9.5 to 10.5 after. Each pair of runs had shaders changed a little, so that the driver had not
seen them; runs on the same shaders again were no faster, so these are likely first loads, which
is not shown.

## Consequences

- Ticks, random state, events, hashes and recordings do not change; the drift hash is the
  same. Pictures after loading are the same.
- Still in one frame: environment maps, probes and crowds; the loading picture's paint (about
  5 ms) in the loading's first frame. A headset's last loading frame prepares without drawing
  the eyes. The headset loop is not measured on a
  real GPU (`docs/ai/UNVERIFIED.md`).
- No `unsafe`.

## Checks

`engine-render/tests/prepare_steps.rs` (a world over steps draws the picture one prepare
draws; a prepare finishes what a step began), `steps.rs` (nothing starts while the GPU is
behind), `scene_loading.rs`; `engine-core/tests/
scene_build.rs` (a read restore is the same restore); `engine-save/tests/held_load.rs` (F9
held, a migrated save, a missing slot, no save while loading).
