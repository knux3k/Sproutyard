# 0351: How modules follow a live edit

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 3 (performance).
Roadmap package CORE-6.

## Context

A live edit made in place (decision 0350) skips `Module::init`. Most modules read components
every tick and already follow entities a script spawns or destroys, so they need nothing.
Some build state once in `init` (a file a value names, a world built from settings) or refuse
a scene there (a body with `Position`, an `Animator` without a model, a bad script import).
An edit in place must not slip past those refusals or leave stale state.

## Options

1. One engine-wide list of types that always reload. Simple, but the engine cannot know a
   game module's types, and physics types would all reload, which covers most edits.
2. A per-module list only. Physics would still list its body types.
3. A per-module list for what truly needs a rebuild, plus a hook that lets a module follow
   the touched entities itself and refuse what its `init` would refuse.

## Decision

Option 3: two default methods on `Module`.

- `reload_on_edit() -> &'static [&'static str]`: names whose edit reloads the world. Default
  empty. Physics: `PhysicsSettings`. Input: `InputConfig`. Jobs: `JobSchedule`, `JobData`. Navigation:
  `NavSurface`, `NavArea`. Saves: `SaveFormat`. Scripts: `Script`. Tile maps: `TileMap`. World
  UI: `UiFontConfig`. Core adds `PrefabSet`.
- `edited(world, ids) -> Result<()>`: runs after the change for the created or changed ids.
  Default does nothing. Physics removes the bodies of those ids and every joint touching
  them, and builds the bodies again from their components at once, with the same checks as
  at load; joints come back at the next tick, as after a script spawn. Every other body is
  kept. Animation reads the rig of a new glTF `Model` at once (files are never read during a
  tick), runs load's checks on a touched animated entity and poses again.
- A game's own module that builds state in `init` lists its types or implements `edited`; a
  module that only reads components each tick needs neither.

## Consequences

- A `Position`, `Velocity`, `Transform`, `Model`, `Collider` or `RigidBody` edit is made in
  place, and a combination physics or animation refuses at load is refused at once.
- Edits of the listed types cost a reload, as every edit did before.
- `TypeEntry::remove` was added to the registry so a component or resource can be taken out
  by name.
