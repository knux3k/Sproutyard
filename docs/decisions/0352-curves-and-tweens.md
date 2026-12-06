# 0352: Curves and tweens

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 2 (tokens), 3 (performance).
Roadmap package CORE-7.

## Context

Easing a value over time (a door, a fading panel, a camera move) was written by hand in every
script. The porting table listed Unity's `AnimationCurve` and Unreal's `UCurveFloat` as gaps.

## Options

1. Do it in the script prelude (JS math, a timer per tween). Every script re-implements the
   state, f64 math differs from the engine's f32, and nothing survives a save.
2. A resource holding all tweens. One list for the whole game, so an entity's tweens cannot be
   copied, spawned or deleted with it.
3. A component `Tweens` on the entity whose field is eased, written by one system.

## Decision

Option 3, in `crates/marionette-core/src/tween.rs`.

- `Tweens { list }` is an opt-in registered component (saved, hashed). An entry holds the
  target as a text path (`"Tint.a"`: component, then field path), `from`, `to`, a `start` tick,
  a `length` in ticks, an `ease`, `repeat`, `forever` and `yoyo`. Nothing in it changes while it
  runs: the value at a tick is a function of the entry and the tick, so a save and restore in
  the middle gives the same hash as no save, and nothing accumulates rounding.
- The system runs in `Stage::Logic` after the built-in integration, so an easing wins over the
  same tick's `Velocity` for the same field. Time is game time (`time::game_tick`), so pause
  freezes tweens. Entities are visited in scene-id order; off entities are skipped (their
  clock keeps running).
- Writing by name: `Registry` keeps a `get_mut` function pointer per component and puts a
  table of them into each world as the unregistered resource `ComponentAccess` (never saved
  or hashed). The target must be an `f32` field. A target that cannot be written drops the
  entry with a `tween_failed` event and a code, once, instead of failing every tick.
- `Easing` is a unit enum (16 names: Linear and Quad, Cubic, Back, Bounce, Elastic, each in,
  out, in-out); `ease` is exactly 0 at 0 and 1 at 1 and clamps. Elastic uses `libm` for `powf`
  and `sinf`, as the pointer code does. `Curve` (keys of time and value, step, linear or cubic
  Hermite with slopes from the neighbouring keys) is a plain value with a pure `at`.
- Scripts: `engine.tween(entity, path, to, seconds, options)` reads the field now and writes
  one entry (replacing one for the same path); `engine.ease(name, t)` and
  `engine.curve(keys).at(t)` call the same Rust functions.
- Finished entries are removed after a `tween_done` event. The component stays, with an empty
  list, so the entity does not move between tables.

## Consequences

- A scene without `Tweens` runs one empty query per tick; every pinned hash is unchanged.
- 10,000 tweens cost 1.6 ms per tick (release, 4-core cloud machine): the path is parsed and
  the component found by name each tick. Budget test `tween_budgets` holds it under 4 ms.
  A later change could cache the resolved target per entry if a game needs more.
- Only `f32` fields can be eased. Other numbers (integers, `f64`) and non-numbers are refused
  with `tween.not_a_number`; a script wanting them writes the value itself with `engine.ease`.
- Open: the camera rails (ANI-7) and UI transitions (UI-7) will want curve sampling over a
  list of entities and tweens that start from a component rather than a number; both fit as
  new entries of the same component or a sibling component, without changing this one.
