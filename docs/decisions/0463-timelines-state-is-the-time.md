# 0463: Timelines are files of tracks whose state is a function of the time

Date: 2026-12-12. Status: accepted. Package ANI-7.

## Context

Intros, endings, boss entrances and tutorials are sequences over time across many entities.
Scripts can do them with timers, but nobody can read or check the result, a save in the
middle has to restore every timer, and a skip button has to know every end state by hand.
Unity has Timeline (tracks of clips, activation, signals, Cinemachine shots) and Unreal has
Sequencer. The engine needs the same as a file an agent writes and checks, deterministic,
saved by the scene alone, and skippable to exactly the state playing through reaches.

## Decision

- A timeline is a file, `*.timeline.json` (`"format": "sproutyard.timeline"`, version 1,
  `length` in seconds, `tracks`), played by the new component `Timeline { file, playing,
  time, skippable, skip }` in a new module crate, `engine-timeline` (feature `timeline`,
  default). Scenes stay flat: the file names entities by their scene `name`, bound to
  entities when the scene loads, on a live edit and when the file changes on disk, never
  during a tick. Problems are refused with stable codes naming the file and a JSON pointer
  (`timeline.file`, `timeline.track`, `timeline.target`, `timeline.clip`).
- Eight track kinds: `clip` (the target's `Animator`), `path` (along a `Path` through the
  core `PathAccess` hook, so the crate does not depend on the path module), `tween` (a
  component field through the core tween writer), `active` (`Inactive`), `camera` (decision
  0464), `sound` (the audio module's `sound_request` event), `event` (`timeline_event`) and
  `caption` (the target's `UiText`).
- The time in the component is the whole state. Each tick in `Stage::Logic` play moves from
  `time` to `min(time + dt, length)` in `f32`, so steps chain exactly. A state track writes
  what it holds at the new time, a pure function of its keys and the time: the clip track
  sets every `Animator` layer (time since its key times speed, cross-fade weight with
  target equal to weight, so the animation step leaves weights alone); ranged tracks (path,
  tween) hold at their ends. A state track writes only while its span runs (from its first
  key or `start` to the end or `end`), so game code may move its targets before and after.
  One-shot keys fire when a step covers them, `[from, to)`, and the ending step also covers
  the end, so each fires once.
- Skip: `skip` on a `skippable` timeline makes the next step go straight to the end. State
  tracks write their end values; event keys not yet fired fire in that tick (game logic
  hears them); sound keys do not (a skipped scene is silent). A refused skip logs
  `timeline_skip_refused`. The step that reaches the end stops play and logs `timeline_end`
  with `skipped`.
- Within a tick, timelines run in scene-id order, tracks in file order with camera tracks
  last (a shot moved this tick is seen where it is now).
- Opt-in: a world without `Timeline` gets no resource and its system returns at once; every
  existing hash and image stays.

## Consequences

- A save mid-way restores a timeline from its component (proven against an uninterrupted run),
  and skipping and playing through end with the same content hash.
- Focuses: modularity (one optional crate, a file per sequence, other modules reached through
  core hooks), tokens (a check that lists tracks, a contact sheet instead of watching),
  performance (a few keys per track, tick p99 0.07 ms for the example in release), graphics
  (none of its own).
- What the timeline writes overrides the same state set elsewhere while its span runs: an
  animation graph on a clip target, a `LookAt` on the driven camera. `timeline_check` warns
  (`timeline.override`).
- Entities spawned at run time cannot be named (names bind at load). A `Timeline` added at
  run time naming an unread file logs `timeline_error` (`timeline.not_loaded`).
- Not built: nested timelines, blending two timelines, per-language captions, scripted calls
  (`engine.timeline...`): scripts set the component's fields.
