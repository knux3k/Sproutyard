# 0349: Added scenes

Date: 2026-12-06. Status: accepted.

## Context

Levels share a HUD, a pause menu or a manager; big worlds come in pieces. Before this, one
scene ran at a time: `SceneChange` (decision 0176) replaced everything, and the only way to
put another file's entities in was a prefab copy (decision 0346), which needs the file in the
scene's `PrefabSet` and gives no way to take the whole group away again.

## Decision

- Two request resources in `marionette_core::compose`, honoured by `Sim::step` right after
  the tick that leaves them and then emptied, in headless, windowed, headset and lockstep
  runs alike:
  - `SceneAdd { list: [{ path, tag }] }` adds, in order, each file's entities with fresh
    ids from `SpawnIds` (the counter scripts and prefabs use), every `SceneRef` moved to the
    copies (reflection, as `copy::remap_reflect`), and a `FromScene { tag }` component. An
    empty tag is the path.
  - `SceneRemove { tags: [...] }` deletes every entity whose `FromScene.tag` is listed, and
    their descendants through `ChildOf` (a child a script hung under the HUD goes with it).
  - A list, not one `{ path, tag }`: two adds in one tick both run. Scripts append with
    `engine.addScene(path, tag)` and `engine.removeScene(tag)`.
- Order after a tick: the scene change, then removals, then adds. Add requests left in the
  same tick as a change are carried into the new scene and run after its load (one tick
  changes the level and adds the HUD to it); removals of that tick go with the old scene.
- An added file is parsed and validated like a scene, then copied from the checked values
  (typing every value through reflection is the costly part, so it is done once). Its
  resources are ignored and named in one `scene_add_resources_ignored` event per add. Relative
  asset paths in it resolve against the running scene's folder, as the add path itself does:
  keep added files beside the scenes that add them.
- Modules follow the new entities as they follow a live edit's new entities (decision 0350):
  `Off` markers, children's places, then each module's `edited(ids)`. No module's `init` runs
  again, so bodies, sounds and scripts already running are untouched. A module refusing the
  copies (as a load would) undoes the add: the copies go, the id counter is put back.
- Each request logs one event: `scene_added { path, tag, first, count }`,
  `scene_add_failed { path, tag, error }` or `scene_removed { tag, count }`.
- `FromScene` is saved and hashed, so a removal after a load finds the same entities.

Rejected:
- Loading the file through `PrefabSet`: a prefab is a template placed many times; an added
  scene is placed once and removed as a group, and must not have to be listed first.
- Running each module's `init` after an add (simple, but rebuilds every body and restarts
  every script of the running scene).
- Keeping an added file's resources (lights, physics settings): two files would fight over
  one value; the running scene owns them.

## Open question: entities that survive a scene change

Not built. A design would mark entities (`KeepOnChange`) that move into the next scene. The
hard part is ids: the new file's ids may collide with kept ones, and references between kept
and new entities cannot be checked when the file is written. One rule would move kept
entities above the new file's largest id at the change and remap references among kept
entities only, refusing a kept entity that refers to one not kept. Until it is decided, a
game keeps values in `GameState` (decision 0348) and re-adds shared scenes in each level.

## Consequences

No existing scene has the resources, so the drift hash and every pinned state hash stay the
same. An add loads its file on the tick: a 1,000-entity file took about 17 ms in a release
build on a cloud container, a hitch a game should place at a loading moment; loading in the
background is AST-8. Measured flat over 100 adds and removes of that file (stability mode
`scene-add-cycle`).
