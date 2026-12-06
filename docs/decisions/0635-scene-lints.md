# 0635: Scene lints answer "why does it not show, move or sound" before a run

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

Most lost turns of an agent are "I added it and nothing shows, moves, collides or sounds".
The engine could tell, and stayed silent: `scene_validate` checked the schema and one
cross-component case (`physics.character_cuboid`, decision 0425). Package TLS-4 asks for a
set of checks with stable codes, a pointer and a fix, each a pure function with a cost limit.

## Options

1. Load the scene into a world and check the typed components. Exact, but a load runs every
   module (physics builds bodies, scripts compile), costs far more than a validation should,
   and stops at the first load error.
2. Check the parsed scene's JSON values, with one shared reading of it (world poses through
   `ChildOf`, switched-off entities, cameras' views) and the files beside it, all capped.
3. Leave it to `observe_explain` (decision 0636) after a run.

## Decision

Option 2, in `crates/marionette-agent/src/lint.rs`, called by `scene_validate` and
`project_validate` with the scene's folder. Warnings never fail validation.

- Fourteen new codes next to `physics.character_cuboid`, as constants in `lint::codes` (so
  `surface.txt` promises them): `camera.none`, `camera.sees_nothing`, `model.no_meshes`,
  `light.none`, `physics.body_no_collider`, `physics.layers_never_meet`,
  `physics.ball_scale`, `physics.starts_inside`, `input.unbound_action`, `ui.zero_size`,
  `ui.off_screen`, `file.missing`, `script.find_shared_name`, `scene.far_coordinates`.
- Each check is one function over `lint::World` (poses, off entities, ids) and reports at
  most three entities per code; the third's message counts the rest ("(n more like it)").
  Every check is linear in entities except the two that compare pairs (bodies against static
  colliders, cameras against drawings), which stop after 200,000 pairs. Files: at most 32
  per scene, 1 MiB each; a glTF file is read only for its JSON part.
- The checks stay quiet when they cannot know: a camera or drawing that something moves at
  run time (`Script`, `Follow`, `Tweens`, bodies, characters, XR) is not judged at tick 0;
  a body counts as inside a static collider only when its centre is; a screen node is off
  screen only when it is off on both 1280x720 and 3840x2160; a script's actions and
  `engine.find` names are read from string literals that are the whole argument in the entry
  file (imports are not followed); dotted actions (`pointer.x`, `save.load`) and actions set
  by `UiButton` or `UiContent` count as bound.
- A scene added to another (`SceneAdd`) has no camera of its own: `camera.none` fires only
  when the scene draws something.
- One fixture scene per code in `crates/marionette-agent/tests/fixtures/lints/` raises exactly
  that code (`lint_ops.rs`), and `quiet.scene.json` raises none.

## Consequences

The proof games and both starter games raise nothing new. Found on main: Ember Run's player
and three examples keep `physics.character_cuboid` (from decision 0425; changing the collider
changes pinned hashes), and `examples/inactive.scene.json` gets `physics.ball_scale` (a ball
under a flattened parent). `physics.body_no_collider` warns at validation what the physics
module refuses at load (`physics.missing_collider`). A new check costs one function, one code
constant and one fixture.
