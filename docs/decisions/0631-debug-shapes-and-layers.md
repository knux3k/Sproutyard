# 0631: Debug shapes and named layers live outside the hashed world

Date: 2026-12-10. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

An agent sees a picture but cannot tell which box is entity 41, where a collider really is or
what path an agent is following. Overlays must never change the simulation (TLS area rules).

## Options

1. Debug components in the scene. They would be saved, hashed and shipped.
2. Debug draw as an editor-only overlay. Headless `observe_screenshot` could not use it.
3. A plain list of shapes in an unregistered resource, plus named layers: functions that read
   the world and fill that list on demand. Nothing is stored for layers, so a layer that is
   off costs nothing.

## Decision

Option 3, in `engine_core::debug`.

- `DebugList` holds shapes (line, box, sphere, capsule, arrow, text), at most 20,000; the rest
  are counted as dropped. `DebugShapes` is the resource scripts write to: bounded at 4,096,
  each shape lives `frames` ticks. It is not registered, so it is never in a snapshot or a
  hash; only hosts that observe (agent sessions and observe runs) insert it, so a packaged
  game has none and `engine.debug.*` does nothing there.
- `DebugLayers` is the registry: `DebugLayers::add(world, name, about, fn(&World, &mut DebugList))`
  from `Module::init`, the way `QuadDrawHooks::add` works. Layers by owner: core (`names`,
  `ids`, `cameras`, `lights`, `bounds`), physics (`colliders`, `triggers`, `contacts`,
  `joints`, `velocity`), navigation (`nav`), audio (`sounds`).
- Lines are drawn as ribbons through the quad draw hooks' vertex type with the one shared
  builder `engine_core::ribbon::ribbon` (FRM-4 made it); a line is about 2 pixels wide at any
  distance (width grows with distance to the eye).
- A layer never mutates the world (`&World`), so the state hash is equal with every layer on;
  a test checks 600 ticks.
