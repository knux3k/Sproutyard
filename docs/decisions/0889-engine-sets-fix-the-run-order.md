# 0889: The engine's systems run in named sets, chained in each stage

Date: 2026-12-25. Status: accepted. On decisions 0022, 0357, 0633, 0698, 0850.

## Problem

A game reported that adding one system of its own changed two of its parity results. bevy
orders two systems that have no constraint between them by the shape of the whole schedule
graph, so a new node anywhere can reorder them. Inside the stages almost every pair of engine
systems from different modules had no order. With every engine feature on and one game system
that does nothing added to `Stage::Logic`, the run order changed: the fluid passes moved from
after terrain to after the built-in motion and the crowds, and in `Stage::Input` the ask
module moved after the first widget system (`crates/engine-cli/tests/schedule_order.rs`
showed it on main at 809555a; the two scenes it runs kept their hashes, the order did not).

## What had no order

bevy's own conflict list (`ScheduleGraph::conflicting_systems` after a build, all features)
named these pairs, all in the same stage, none ordered:

- `Stage::Input`: `log_rumble` and `apply_game_speed` with each other and with the widget
  systems (`ui_rays`, `canvas_taps`, `ui_step`, `ui_bind`); settings `requests` with the
  widget systems; ask `deliver` with the widget systems and the console.
- `Stage::Logic`: nearly every pair across modules: `sky::advance`; physics `structure_tick`
  and `wind_tick`; `xr_tick`, the hands chain and `hand_haptics`; `ui_place`; `run_schedules`;
  `nav_tick`; `path_tick`; `timeline_tick`; `tilemap_tick`; `gridmap_tick`; `terrain_tick`;
  the fluid chain; the built-in `random_impulse`, `follow`, `integrate`, `tween::run`,
  `ghost::play`, `sprite::resolve_frames`, `slow::run`, `sprite::animate`; `crowd_tick`.
  Inside core, `ghost::play` with both sprite systems, and `sky::advance` with the rest.
- `Stage::Effects`: every pair of `play_sounds`/`advance_music`, `graph::step`/`animate`,
  `xr_follow`, `trail_record`, `nav_bake`, `scatter_tick`, `ghost::record`.
- `Stage::End`: `active::forget`, `terrain_end`, `time::count`/`advance_clock`.
- Outside the stages: `latch` and the tick-start `Off` update; in a paused tick's
  `LivePass::Effects`, `hierarchy::place`, the animation chain, `xr_follow` and `ui_place`
  (this one moved in the test once the stages were fixed).

## Decision

`crates/engine-core/src/sets.rs` gives each group of engine systems a public `SystemSet`,
chained inside its stage in the order the systems ran on main before this change, so no
result moves. Every engine system is in one set and ordered inside it (three new links:
`log_rumble` before `apply_game_speed`, `ghost::play` before `sprite::resolve_frames`, `latch`
after the tick-start `Off` update).

| Stage | Sets, in order |
| --- | --- |
| Input | `InputSet::Devices`, `Settings`, `Ask`, `Ui`, `Console` |
| Script | `ScriptSet::Scripts` |
| Logic | `LogicSet::Sky`, `Physics`, `Hands`, `Ui`, `Jobs`, `Nav`, `Path`, `Timeline`, `TileMap`, `GridMap`, `Terrain`, `Fluid`, `Motion`, `Slow`, `Crowd`, `Sprites` |
| Physics | `PhysicsSet::Step` |
| Effects | `EffectsSet::Audio`, `Anim`, `Xr`, `Line`, `Nav`, `Scatter`, `Ghosts` |
| End | `EndSet::Active`, `Terrain`, `Clock` |
| `LivePass::Effects` | `LiveEffectsSet::Place`, `Anim`, `Xr`, `Ui` |

- The chains ignore deferred commands, so they add no sync point of their own. bevy still
  applies pending commands before an exclusive system that now follows a system with commands:
  `requests` (settings) before the widget systems, `resolve_frames` before `slow::run`. Both
  only insert things the later systems do not read, except that a setting button's first
  request is now seen by `ui_bind` the same tick (before, a bound widget's write that tick was
  overwritten when the deferred insert landed).
- A game system (any system in a stage that is in no engine set) that names no place runs
  after the stage's last engine set. "Names no place": neither it nor anything joined to it by
  an order or one of the game's own sets is ordered against a stage, an engine set or an engine
  system. Such a group goes after the last set as a whole, so the rule adds no cycle. A group
  that is ordered against the engine is placed by its own orders only. A function added as two
  systems keeps no default (bevy orders a function's systems only all together).
- `Sim::system_order` lists the run order with the profiler's names (`module:stage#n`).
- The sets are exported by engine-sdk and listed in the surface file. The fluid module only
  gained `.in_set(LogicSet::Fluid)` on its registration (it keeps `Stage::Logic`, a redundant
  membership bevy drops).

## How a game uses them

```rust
schedule.add_systems(dig.in_set(Stage::Logic).before(LogicSet::Terrain)); // before the ground is rebuilt
schedule.add_systems(tally.in_set(Stage::Logic)); // after the engine's logic, before physics
```

## Checks

`crates/engine-cli/tests/schedule_order.rs`: the standard engine runs in the order recorded
from main, the same engine with one or two game modules keeps that order and the state hash
on two scenes, and the game's systems sit where the rule puts them. The drift hash and the
pinned hashes of the engine-cli scene tests did not move.
