# 0350: Live session edits apply the change, not the scene

Date: 2026-12-06. Status: accepted. Focuses 3 (performance), 1 (modularity).
Roadmap package CORE-6.

## Context

An edit of a live session (`entity_create`, `entity_update`, `entity_delete`,
`component_set`, `component_remove`, `resource_set`, `resource_remove` with `session`) went
through the session's `SceneIndex` (decision 0270) and then `Sim::reload_scene` of the whole
edited scene. Every edit cost a full world build: each entity spawned again, each module's
`init` run again (physics world, script engine, rigs, font). On a 10,000 entity session one
`component_set` cost about as much as loading the scene. Tuning a running game is one value at
a time, between ticks, so this was the cost an agent or a person paid most often.

## Options

1. Keep the reload, make loading faster. Every edit still scales with the scene.
2. Diff the world against the edited scene and patch the difference. Still reads the whole
   world for every edit.
3. Apply the edit's own change to the world: insert, replace or remove the named components,
   spawn or despawn the named entity, then bring derived state up to date and let modules
   follow the entities touched. Fall back to the reload for what cannot be followed in place.

## Decision

Option 3, in `crates/marionette-core/src/live_edit.rs`.

- `LiveWorld` answers the same calls as `SceneIndex` (`entity`, `next_id`, `create`,
  `replace`, `delete`, `set_resource`, `remove_resource`), and the agent's edit operations
  run one closure on either, through a two-case enum (`edit.rs`, `Edits`). For a session the
  order is: in place, else the indexed reload, else the whole-scene path that reports the
  problem. A call that is not taken returns `None` with the world exactly as it was.
- Checks look only at what changed: each changed value is typed and checked by its own rule,
  its references must name live entities, and a `ChildOf` must not make the entity its own
  ancestor. A delete also looks for entities that refer to the one going (the one walk over
  the world; a refused delete falls to the whole-scene path, which removes children).
- After a change: `Off` markers are rebuilt (a new entity is not a switch, as after a reload),
  children are placed again, then each module's `edited` hook runs for the touched ids
  (decision 0351). A hook's refusal undoes the edit.
- `LiveIds` (scene id to entity) is kept on the session between edits and dropped by
  anything else that reaches the session, as the indexed copy already was. A batch of
  session edits no longer waits for one reload at the end: each edit lands as it runs.
- Types that need a reload: `PrefabSet` in core, and what each module lists (decision 0351).
- The built-in panel font was baked again on every world build; it is now baked once per
  process. A small world's load in a debug build fell from about 160 ms to 4 ms (cloud
  container), so reloads, restores and the edits that still reload all gain.

## Consequences

- What a taken edit leaves equals what a reload of the edited scene leaves in every saved and
  hashed value: `crates/marionette-agent/tests/live_edits.rs` runs 1,000 random edit sequences
  drawn from the JSON Schema of every registered component and resource against an agent with
  `whole_scene_edits`, and checks the hash after every edit and that a refused edit leaves
  the hash as it was.
- Runtime state that is not saved differs on purpose: untouched entities keep theirs (a
  body's contacts and sleep, a script's variables), where a reload started them afresh. Ticks
  after an edit can therefore differ in the last bits from ticks after a reload.
- The edit's `diff` names the edited entity only (as the indexed path's did), not children
  that moved with it.
- Budget in `engine_budgets`: one `component_set` on a 10,000 entity session after a tick,
  under 5 ms and under 5% of a reload in a release build.
