# 0407: View-only emitters and lights through frame hooks

Date: 2026-12-03. Status: accepted. Focuses 1 (modularity), 3 (performance). Roadmap
package REN-13.

## Context

The renderer draws only entities with a scene id, and every such entity is in snapshots and
the state hash. An emitter that exists only for the picture (weather round the viewer, a
spark at a tool, a lamp on a preview) then becomes world state: it sits in every save, takes
a scene id the simulation's next entity would have had, and makes a run's hash depend on
what was drawn. Models, quads and sprites already have frame hooks that add draws outside
the scene (`BulkDrawHooks`, `QuadDrawHooks`, `SpriteDrawHooks`); emitters and lights had
none.

## Options

1. Frame hooks for emitters and lights, like the existing ones.
2. A marker component that keeps an entity out of snapshots and the hash while it is still
   drawn. Touches snapshot, hash, scene id and diff code everywhere, and an entity that
   is in the world but not in its saves is a trap for every system that queries it.

## Decision

Option 1. `ParticleDrawHooks` (a module's `fn(&World, &QuadContext, &mut Vec<ViewParticles>)`,
each `ViewParticles` a world matrix, a `ParticleEmitter` and its `ParticleParts`) and
`LightDrawHooks` (`ViewLight`: position, radiance, range, optional spot cone), registered in
`Module::init`, in `crates/marionette-core/src/particles.rs`. `extract` calls them after
the scene's own emitters and lights: hook emitters follow in hook order with entity 0, hook
lights follow the scene's point and spot lights and cast no shadow. Neither is in the
scene, the schema, a snapshot or the state hash. Scripts that want view-only effects ask
the game's module.

## Consequences

Test: `view_only_emitters_and_lights_stay_out_of_the_state` (same hash with and without
the hooks; the hook's emitter is drawn). The hooks run every frame, so a module keeps its
list small and cheap.
