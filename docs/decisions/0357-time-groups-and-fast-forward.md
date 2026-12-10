# 0357: Time groups: a paused world with live entities, and fast forward to 64

Date: 2026-12-10. Status: accepted. Focuses 1 (modularity), 3 (performance). Roadmap
package CORE-11. Builds on 0340 (time control).

## Context

With 0340 a paused game ran only the scripts of `WhilePaused` entities. Animation, particles,
world panels, hands and headset tracking stood still, so a player's hands and a menu in the
world did not work while the world was stopped. `scale` stopped at 8, and the real-time loops
ran every tick owed (up to 8 per frame), so a faster speed would have stalled a slow machine.

## Options

1. A second schedule for paused ticks, with its own copy of every module's systems. Two
   orders to keep in step; modules register twice in two places.
2. Lift the stage run conditions and make every system check the pause and the marker. Every
   module, game modules included, must remember it.
3. Keep the stages stopped and add a live pass: sets that run only in a paused tick, where a
   module puts a second copy of the systems that should stay alive, each reading `LiveOnly`
   to touch `WhilePaused` entities only.

For fast forward: (a) run every tick owed and let the frame rate fall; (b) cap ticks per
frame at a count; (c) stop when the frame's share of real time is spent, and report the speed
reached.

## Decision

Option 3 and (c), in `crates/engine-core/src/time.rs`.

- `LivePass { Move, Bodies, Effects }`: chained sets after `Stage::Effects`, before
  `Stage::End`, each with the run condition "this tick is paused". `LiveOnly::of(world)` is
  true there; `skips(world, e)` is true for an entity without `WhilePaused`. A module whose
  systems ignore it is not affected: they stop with their stage as before.
- What stays alive on a `WhilePaused` entity: animation and animation graphs
  (`LivePass::Effects`), its world panel's anchor and facing, its `Hand` (aim, grab, carry),
  headset rigs, tracked entities and headset hands (`LivePass::Move`), children placed
  (`LivePass::Effects`), and its particles (drawn on the tick counter; other emitters stand at
  the end of the last tick that ran, `ParticleDraw::frozen_at`). Not alive: tweens, sprite
  frames, navigation, crowds, wind and other logic; a script on the entity can do that work.
- What a live entity may do to a paused one: hold and move it. A held object is put where the
  hand wants it by its `Transform` (`carry::place`), dynamic or not, because no step would move
  it by velocity. The physics module's live system (`LivePass::Bodies`) puts every dynamic or
  kinematic body whose `Transform` changed at its new pose without a step, keeping its
  velocities; untouched bodies compare equal bit for bit and are left alone. Forces wait: a
  throw writes velocity, which the world uses when it runs again. A rig riding a body does not
  move with its body (the body is paused).
- `TimeLimits { max_scale }`, an opt-in registered resource, 1 to 64. `TimeControl.scale` is
  now stored up to 64 (was clamped to 8 on load); the speed used (`time::speed`) is clamped to
  `max_scale`, or to 8 without `TimeLimits`, so a scene without it runs as before.
- Real-time loops (window `Pacer`, editor play mode, headset loop): the accumulator's cap is
  8 frames' worth at the asked speed (8 ticks at speed 1 or below, as before). `FrameShare`
  stops a frame's ticks once 8 ms (screen) or 4 ms (headset) of real time are spent, only while
  the speed is above 1, and drops the rest owed; so speed 1 is unchanged. It writes the speed
  reached to `TimeSpeed` (simulated seconds per real second over half-second windows), an
  unregistered runtime resource: never saved, hashed or read by a tick. Headless runs, live
  sessions, stability runs and lockstep frames step whole ticks; lockstep peers follow the
  host's frames as before.
- `time_info` operation: tick, game tick and seconds, paused, speed asked, limit, and the speed
  reached where a loop wrote it. Script value `engine.time`: the same without the speed reached,
  which differs between machines and would make runs differ.

## Consequences

- A scene without `WhilePaused` on animated, held or panel entities, and without `TimeLimits`,
  computes exactly what it did: drift hash unchanged. A paused scene with a live `Hand` holding
  a paused object now moves that object (that is the feature).
- Particles of a paused game no longer move (they did, on the tick counter, contrary to 0340's
  note). After a resume, an emitter's continuous pattern jumps once to the tick counter's time.
- Cost: none in a running tick (the live sets' condition is false). A paused tick runs the
  live copies, each a scan of its module's entities.
- Proof: `crates/engine-cli/tests/time_groups.rs` (a held box follows a scripted grip and a
  live character walks like an unpaused one while the rest stays bit for bit; the same pause
  twice gives the same hash; speed 64 on a fast and a slow machine gives the same hash at the
  same tick), `xr.rs` `fast_forward_keeps_the_headset_rate` (simulated headset in CI), the
  particle extraction test and the unit tests in `time.rs`.
