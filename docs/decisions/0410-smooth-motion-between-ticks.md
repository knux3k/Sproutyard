# 0410: Smooth motion between ticks

Date: 2026-12-03. Status: accepted. Focuses 3 (performance), 4 (graphics), 1 (modularity).
Roadmap package FRM-1.

## Context

The simulation ticks at a fixed rate (60 per second by default); screens refresh at 60, 90,
120, 144 hertz or more. The window and headset loops drew the latest tick every frame, so a
body at constant speed was drawn at repeated positions whenever the rates differed (at 144
frames over 60 ticks: one tick shown for three frames, the next for two), and slow motion
(decision 0340) showed one step at a time. `extract_at(world, alpha)` passed `alpha` only to
bulk-draw hooks and shader time.

## Options

1. Extrapolate: draw the latest tick moved forward by its velocity times `alpha`. No delay,
   but needs a velocity for every kind of motion (scripts set `Transform` directly), and it
   overshoots every stop, turn and collision.
2. Interpolate: keep each entity's placement from the tick before, and draw
   `alpha = accumulator / dt` of the way from it to the latest tick. Exact at every tick,
   never overshoots, costs up to one tick of display delay.
3. Render state double-buffered inside the simulation. Changes what a tick stores and hashes.

## Decision

Option 2, opt-in, entirely outside the simulation.

- Optional resource `FrameInterpolation { on, snap_distance }` (core, `spatial.rs`).
  Absent or `on: false`: every loop draws exactly what it drew before.
- `marionette_render::pace::Pacer` owns the accumulator and a `MotionHistory`: each placed
  entity's (`Transform` or `Position`) translation, rotation, scale and `LookAt` target,
  keyed by scene id. The window loop (`window.rs`) and the headset loop
  (`marionette-openxr`) both step through it. It records the world right before the last
  tick a frame runs (one capture per frame however many ticks ran, none when the resource
  is off), so the history is always the tick before the latest.
- `extract_blended(world, alpha, history)` draws meshes, sprites, particles, lights, probes
  and cameras at the blend: translation and scale straight, rotation along the short arc
  (`Quat::slerp`), then `LookAt` applied to the blended position and blended target.
- No blend (the latest tick is drawn) for an entity that has no record (new this tick, or
  off in the tick before: off entities are not recorded), that moved more than
  `snap_distance` in one tick (a teleport), or whose `MotionSnap.count` changed since the
  record (scripts snap on purpose: add `MotionSnap` or add 1 to its count).
- Shader and particle time follow the drawn moment: `(tick - 1 + alpha) * dt` with the
  resource on.
- Headless screenshots (`observe_screenshot`, reference images) keep calling `extract`:
  the exact tick, no history.

## Consequences

- `state_hash` cannot change: the history is never in the world. A test runs the same scene
  with the resource on and off through the pacer and compares hashes.
- Up to one tick of display delay (16.7 ms at 60 ticks), stated in the resource's text.
- Cost: one capture per frame plus one lookup per drawn entity; measured for 10,000 moving
  entities in `crates/marionette-render/tests/frame_interpolation.rs`.
- The editor's play mode (`marionette-editor`) still draws the latest tick; it can use the
  same `Pacer` later.
