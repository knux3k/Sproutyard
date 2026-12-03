# 0340: Time control: pause, slow motion, fast forward

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (tokens), 3 (performance).
Roadmap package CORE-1.

## Context

Every game needs a pause that keeps its menu alive; slow motion, fast forward and a game speed
setting are common (and an accessibility option). Time was `FixedStep { dt }` and
`SimClock { tick }` only; the porting table listed Unity's `Time.timeScale` as a gap. A host
"pause" (an editor or live session that stops stepping) also stops the menu.

## Options

1. Change `dt` for slow motion and stop calling `step` for pause. Changes every result that
   reads `dt`, makes physics depend on the speed, and stops the menu too.
2. Each module checks a pause flag in its own systems. Every module and every game module
   must remember it.
3. A resource `TimeControl` in core. Pause is a run condition on whole stages; `scale` is read
   by the real-time loops only, so `dt` and every result per tick stay the same.

## Decision

Option 3, in `crates/marionette-core/src/time.rs`.

- `TimeControl { paused, scale, paused_ticks }` is a registered resource (saved, hashed, sent
  to late joiners), opt-in. Its value rule refuses a scale that is not a finite number and
  clamps the rest to 0.05..8. `WhilePaused` is a registered marker component.
- Pause is decided once per tick, at its start (`TickPause`, derived and never saved): a
  change made during tick T takes hold from T + 1, so every tick is wholly paused or wholly
  running. A paused tick runs `Stage::Input`, runs `Stage::Script` for `WhilePaused` entities
  only (0341), skips `Stage::Logic`, `Stage::Physics` and `Stage::Effects` (run conditions on
  the stage sets, so game modules' systems in those stages stop with no code of their own),
  and runs `Stage::End`, where the engine adds 1 to `paused_ticks` before the tick counter
  advances. Game time is `tick - paused_ticks` (`time::game_tick`).
- Systems outside the stage sets still run while paused: `Off` updates, `ChildOf` placement
  (parents do not move, so children stay) and script switch hooks.
- `scale` never changes `dt`. The window loop, the editor's play mode and the XR loop add real
  time times `scale` to their accumulator (`time::accumulate`, the cap of 8 ticks kept). A
  headless `--ticks N` run, live sessions, stability runs and lockstep frames run whole ticks
  as before; lockstep clients run the host's frames, so they follow its speed. The engine has
  no real-time lockstep host loop: a game's own loop calls `time::accumulate`.
- An editor or session "pause" (the host stops stepping) is unchanged.

## Consequences

- A scene without `TimeControl` computes exactly what it did: the latch writes nothing, the
  conditions are true, the count returns at once. Drift hash and every pinned hash hold.
- Cost per tick: one resource read at the start and one per skipped stage.
- Not in this package: animation and particles on `WhilePaused` entities stay frozen, world
  UI panels (`ui_tick`, `Stage::Logic`) and XR hand tracking (`xr_tick`) stop while paused,
  so a pause menu today is screen UI or script-driven; sounds wait for AUD-2's pending part
  (`pause_with_game` buses).
- Proof: `crates/marionette-cli/tests/time_control.rs` (pause, timers, equality with an
  unpaused run, save while paused, `net_simulate`), the unit tests in `time.rs` (including
  the real-time step at scale 0.5), stability mode `time-control`.
