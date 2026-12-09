---
name: sproutyard-build-scene
description: Create or change a Sproutyard scene (entities, components, resources, input actions) through validated operations, then look at it. Use when adding objects, a level, a camera, physics, UI, sounds or controls, or when a scene edit is refused.
---

# Build or change a scene

Never hand-edit `*.scene.json`: operations check every edit against the schema, write
canonical JSON and return a diff. A refused edit changes nothing and returns diagnostics
(code, JSON pointer, entity, fix): apply the fix and retry.

Run operations as `sproutyard op <name> '<json>' --json`, or as MCP tools.

## Loop

1. `project_validate` before and after a batch of edits; warnings name likely mistakes.
2. Before using a type, `project_schema` `{"types": ["Collider"]}` gives its JSON Schema
   (`{}`: counts per group; `group`: names). All fields required; entity references: ids.
3. Edit:
   - `scene_create` (`template` `empty`, or `basic`: camera, light, ground).
   - `entity_create` with `components`, `entity_update` to set and remove several at once,
     `component_set`, `component_remove`, `entity_delete`.
   - `entity_attach` (`id`, `parent`) makes an entity follow another without moving it: it
     adds `ChildOf` (parent id and local placement). Move a child by setting `ChildOf`; its
     `Transform` is written by the engine. Detach with `component_remove`.
   - `resource_set` for scene-wide settings (`FixedStep`, `PhysicsSettings`, `AmbientLight`).
   - Repeated things are prefabs: `prefab_create`, then `prefab_instantiate` with `file`
     (page `prefabs.md`).
   - Levels: pages `levels.md`, `tilemaps.md`, `terrain.md`, `world-cells.md`.
4. Run: `scene_run` gives a state hash for scene, seed and ticks. To look again and again,
   `session_start`, then `session_step`; edits with `session` change only the live world,
   in place, and `session_save` writes it back.
5. Observe: `observe_tree`, `observe_query`, `observe_entity`, `observe_events`,
   `observe_raycast`, `observe_screenshot` (a PNG path; open it only when needed). Lists are
   paged (`offset`). Why it does not show or move: `observe_explain`.

Many edits at once: a `*.ops.json` file run by `batch_run`; keep it as the scene's recipe.

## Common pieces

| Need | Components |
| --- | --- |
| Something visible in 3D | `Transform`, `Model` (`primitive:cube|sphere|plane` or a glTF path), optional `Material` |
| Glass, leaves, fences | glTF `alphaMode` `BLEND` (see-through) or `MASK` (cut-out), `doubleSided`; or a `Material` with `base_color` alpha below 1 |
| Fire, sparks, smoke, dust | `ParticleEmitter` (image `builtin:soft`, blend Additive or Alpha); drawn from game time, no state |
| Something visible in 2D | `Transform`, `Sprite`; clips, pixel art: `sprites.md` |
| A solid object | `Collider`; `RigidBody` moves it; compounds, terrain: `physics-shapes.md` |
| Wind pushing bodies, blasts | `Wind`, `WindZone`, `physics_blast`: `wind.md` |
| Water, rain | `FluidField`: `fluids.md`; `Weather`: `weather.md` |
| Hinges, ropes, springs, welds | `Joint` (`other` scene id, 0 = world; limits, motors) |
| Layers, fast bodies, pushes | `CollisionLayers`, `ContinuousCollision`, `ExternalForce`, `ExternalImpulse` |
| Overlap and sweep checks | `observe_overlap`, `observe_shape_cast` |
| A player | `CharacterController` plus the actions it names |
| Platforms, steps, ledges | `CharacterOptions` (reports `CharacterGround`), `OneWay`, `OneWayDrop` |
| Controls | resource `InputConfig` naming an action map (`*.actions.json`); scripts read actions, never keys; pads, rebinding, prompts: page `controls.md` |
| Sound | `AudioSource` (heard by an `AudioListener`) |
| Screen UI | `UiNode` with `UiRect`, `UiText`, `UiImage`, `UiButton`; `UiClip` clips; fonts, scaling, `ui_layout`: `fonts.md`; options: `settings.md` |
| Split screen, minimap, monitor | `CameraView`, `CameraTarget`, `RenderLayers`: page `cameras.md` |
| Mouse look, pause menu, Quit | resource `WindowControl` (`lock_cursor`, `close`); bind `window:Focus` to pause on focus loss |
| Behaviour | `Script` (`sproutyard-write-script`) |

Asset paths are relative to the scene file.

## Checks before you finish

- `project_validate` is clean.
- The same scene, seed and ticks give the same `scene_run` hash twice.
- A scenario covers what you built (skill `sproutyard-test-game`).
