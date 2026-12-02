---
name: marionette-build-scene
description: Create or change a Marionette scene (entities, components, resources, input actions) through validated operations, then look at it. Use when adding objects, a level, a camera, physics, UI, sounds or controls, or when a scene edit is refused.
---

# Build or change a scene

Never hand-edit `*.scene.json`: operations check every edit against the schema, write
canonical JSON and return a diff. A refused edit changes nothing and returns diagnostics
(code, JSON pointer, entity, fix): apply the fix and retry.

Run operations as `marionette op <name> '<json>' --json`, or as MCP tools of the same name.

## Loop

1. `project_validate` before and after a batch of edits.
2. Look up a type before using it: `project_schema` with `{"types": ["Collider"]}` returns its
   JSON Schema. All fields are required; references to other entities are entity ids.
3. Edit:
   - `scene_create` (`template`: `empty` or `basic` with camera, light, ground).
   - `entity_create` with `components`, `entity_update` to set and remove several at once,
     `component_set`, `component_remove`, `entity_delete`.
   - `entity_attach` (`id`, `parent`) makes an entity follow another without moving it: it
     adds `ChildOf` (parent id and local placement). Move a child by setting `ChildOf`; its
     `Transform` is written by the engine. Detach with `component_remove`.
   - `resource_set` for scene-wide settings (`FixedStep`, `PhysicsSettings`, `AmbientLight`).
   - Repeated things are prefabs: `prefab_create`, then `prefab_instantiate` with `file`
     (page `prefabs.md`).
   - Levels: blockouts (page `levels.md`); grid maps as one `TileMap` (page `tilemaps.md`).
4. Run: `scene_run` gives a state hash for scene, seed and ticks. To look again and again,
   `session_start`, then `session_step`; edits with `session` change only the live world,
   and `session_save` writes it back.
5. Observe: `observe_tree`, `observe_query`, `observe_entity`, `observe_events`,
   `observe_raycast`, and `observe_screenshot` (a PNG path; open it only when the picture
   is the question). Lists are paged: pass `offset` for more.

Many edits at once: write a `*.ops.json` file and run `batch_run`; keep it beside the scene
as the recipe that rebuilds it. A batch writes the file and
builds a live world once (10,000 creates take about a second), so batch session edits too.

## Common pieces

| Need | Components |
| --- | --- |
| Something visible in 3D | `Transform`, `Model` (`primitive:cube`, `primitive:sphere`, `primitive:plane` or a glTF path), optional `Material` |
| Glass, leaves, fences | glTF `alphaMode` `BLEND` (see-through) or `MASK` (cut-out), `doubleSided` for both faces; or a `Material` whose `base_color` alpha is below 1 (see-through) |
| Fire, sparks, smoke, dust | `ParticleEmitter` (image `builtin:soft`, blend Additive or Alpha); drawn from game time, no state |
| Something visible in 2D | `Transform`, `Sprite` |
| A solid object | `Collider`; add `RigidBody` to make it move |
| Hinges, ropes, springs, welds | `Joint` (`other` scene id, 0 = world; limits, motors) |
| Layers, fast bodies, pushes | `CollisionLayers`, `ContinuousCollision`, `ExternalForce`, `ExternalImpulse` |
| Overlap and sweep checks | `observe_overlap`, `observe_shape_cast` (decision 0311) |
| A player | `CharacterController` plus the actions it names |
| Ride platforms, climb steps | `CharacterOptions` (reports `CharacterGround`) |
| Jump-through ledge, drop down | `OneWay` on the ledge, `OneWayDrop` on the character |
| Controls | resource `InputConfig` naming an action map (`*.actions.json`); scripts read actions, never keys; pads, rebinding, prompts: page `controls.md` |
| Sound | `AudioSource` (heard through an `AudioListener`) |
| Screen UI | `UiNode` with `UiRect`, `UiText`, `UiImage`, `UiButton`; `UiClip` clips; fonts, scaling, `ui_layout`: page `fonts.md` |
| Mouse look, pause menu, Quit | resource `WindowControl` (`lock_cursor` frees or locks the mouse, `close` quits); bind `window:Focus` to pause on focus loss |
| Behaviour | `Script` (skill `marionette-write-script`) |

Paths inside components are relative to the scene file.

## Checks before you finish

- `project_validate` is clean.
- The same scene, seed and ticks give the same `scene_run` hash twice.
- A scenario covers what you built (skill `marionette-test-game`).
