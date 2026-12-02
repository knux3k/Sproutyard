# 0342: Inactive entities

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 3 (performance), 4 (graphics).
Roadmap package CORE-2.

## Context

Games switch parts of a scene off and back on: menus, pooled bullets, doors, optional level
parts (Unity `SetActive`). `Hidden` (0320) only stops drawing: the script, collider and sound
of a hidden entity go on. Despawning loses the entity's values and its scene id.

## Options

1. A field `active` on every component the modules read. Changes the hash of every saved scene
   and needs one write per component.
2. One authored marker that every module checks per entity, walking parents each time. Costs a
   parent walk per entity per system and per frame.
3. An authored marker `Inactive` (saved, hashed) and a derived marker `Off` that the engine
   keeps on every entity that is off (it or an ancestor through `ChildOf` has `Inactive`).
   Modules add `Without<Off>` to their queries.

## Decision

Option 3, in `crates/marionette-core/src/active.rs`.

- `Off` is a bevy component that is never registered, so it is never saved, hashed or shown in
  the reference docs. `refresh` rebuilds it from `Inactive` and `ChildOf` (a walk down from
  each inactive entity) on load, reload and restore, and twice per tick: before `Stage::Input`
  (edits made between ticks) and right after `Stage::Script` (switches made by scripts).
- Each update appends what switched, in id order, to the `OffChanges` resource, emptied in
  `Stage::End`. Readers: script hooks (0343) and `OnStart` sounds. A live edit replaces the
  world; `Sim::reload` compares the old and new off sets so an edit is a switch too (not for a
  `SceneChange` to another file).
- Modules: physics leaves off entities out of the id map it syncs from, so their bodies are
  removed like a despawned entity's and rebuilt from components when they come on; `Velocity`
  and `AngularVelocity` are set to zero first, so a body comes back at rest. Gravity wells
  stop. Audio: no sound events, looping voices and music stop, the listener moves to the next
  one; an `OnStart` sound plays again on the tick its entity comes on. Animation clips hold.
  Navigation leaves out off agents (their path is planned again) and obstacles. World UI
  panels and canvases are not drawn and take no pointers; screen buttons take no clicks. XR
  rigs, hands and grabbables do nothing. Rendering skips models, sprites, particles, lights,
  cameras, probes, screen UI and job draws. Built-in `random_impulse`, `follow` and
  `integrate` skip off entities. `ChildOf` placement still runs, so a child is where its
  parent is when it comes back.
- `observe_tree` and `observe_query` add `"inactive": true` to off entities (absent otherwise,
  so their output for other scenes is unchanged). `Inactive` is edited with `component_set`
  and `component_remove` like any component.

## Consequences

- A scene without `Inactive` computes exactly what it did: the updates find no `Inactive`
  and no `Off`, write nothing and insert no resource. Drift hash and every pinned hash hold.
- Cost: two queries per update when nothing is inactive; with inactive entities, one walk
  over `ChildOf` per update. Rendering looks `Off` up per entity only once a world has one,
  as with `Hidden`.
- Bevy moves an entity between archetypes when `Off` is added or removed; systems that read
  in archetype order already sort by scene id, so order stays deterministic.
- Bulk draw hooks of a game decide for themselves (`marionette_core::active::is_off`).
- Proof: tests named `inactive` in core, physics, script, audio, anim, nav, render and the CLI,
  the world UI test `an_off_panel_is_not_drawn_and_takes_no_clicks`, the XR test
  `an_off_block_is_not_grabbed`, and the stability mode `inactive-toggle`
  (`examples/inactive.scene.json`).
