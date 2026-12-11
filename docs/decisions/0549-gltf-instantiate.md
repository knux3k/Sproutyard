# 0549: glTF files become scenes (`gltf_instantiate`)

Date: 2026-12-10. Status: accepted. Package AST-5. Focuses 1 (modularity), 2 (context), 3
(performance).

## Context

A level laid out in a modelling tool arrived as one `Model`: one entity, no separate
objects, no lights or colliders. Changing the file meant placing it again by hand.

## Decision

Operation `gltf_instantiate { scene, file, prefab?, entities?, at?, name?, light_scale? }`.

- **A prefab, not a new kind of file.** The file's default scene becomes a prefab file
  (CORE-4; default path: the glTF's path with `.prefab.json`) and one linked copy is placed.
  So `prefab_status`, `prefab_sync`, `prefab_apply` and `engine.spawnPrefab` work on levels
  with no new code. `entities: true` places plain entities instead.
- **One entity per node** under one new root (named after the file), placed with `ChildOf`
  from the node's local placement, in file order. A node with a mesh draws its own meshes as
  the piece `file#node#only` (decision 0548). Skinned meshes are left out with a note.
- **Lights** from `KHR_lights_punctual`, read from the file's JSON: point and spot lights
  get engine brightness = candela / 25 (a 60 W bulb of about 70 cd gives 2.8, the engine's
  lamp); directional lights keep their lux value as illuminance (1.0 is the engine's bright
  sun and a modelling tool's default sun). A light with no range gets the distance where it
  falls to 1/20 of its brightness at 1 m. `light_scale` multiplies all of them. Directions
  are the node's -Z in the file's space at instantiation: turning the copy's root later does
  not turn them (light directions are world vectors in the engine).
- **Cameras** from the file's cameras (perspective field of view, near, far; orthographic
  height = 2 × ymag).
- **Colliders** from one rule, node extras first, then the name (case ignored, `-` or `_`
  before the ending):

  | Name | Collider | Drawn |
  | --- | --- | --- |
  | `-col` | `TriMesh` of the node's mesh | yes |
  | `-colonly` | `TriMesh` | no |
  | `-convcol` / `-convcolonly` | `ConvexHull` | yes / no |
  | `-boxcol` / `-boxcolonly` | `Cuboid` around the mesh (`ColliderOffset` to its centre) | yes / no |
  | `-sensor` | sensor `Cuboid` | no |
  | prefix `UBX_` / `UCX_` | `Cuboid` / `ConvexHull` | no |
  | extras `{"collider": "box", "convex", "mesh", "sensor" or "none", "draw": bool}` | as named | as named |

  Every collider node also gets `RigidBody { kind: Fixed }`: a level stands still, and a
  bare collider on a child would otherwise be a kinematic follower (decision 0475), on
  which a character controller was seen to stop after a few steps. A collider needs a mesh;
  one asked for without a mesh is left out with a note.
- **Running again** after the file changed writes the prefab again and syncs the scene's
  copies of it (CORE-4 `prefab_sync`): what a copy owns stays, entities for new nodes are
  added and those for removed nodes go. A node keeps its key in the prefab, and so its
  entity, by its path of names (`Room/Lamp`; a repeated name under one parent gets `~2`).
  A prefab file that this operation did not make from the same glTF is never written over.
- **Import settings** (decision 0551): with a scale or Z-up turn `C`, a node's local
  placement `L` becomes `C L C⁻¹`, since the pieces carry `C` on their vertices.
- Bounded: at most 4,096 nodes per file, at most 8 notes per answer.

## Rejected

- Expanding the file at load time (a component that names the glTF): scenes stay flat
  lists (ROADMAP rules), and overrides need entities to hang on.
- A Unity-like importer setting per file: the naming rule travels with the file and works
  from any modelling tool; extras cover the rest.
- Kinematic level colliders (what a child collider gets by default): they cost a pose
  update per tick each and stopped a walking character in the sample level.

## Focuses

Modularity: built from prefabs and pieces; nothing new at run time. Context: one call turns
a level file into a scene, answers are counts. Performance: fixed bodies, no per-tick cost
for the level itself.
