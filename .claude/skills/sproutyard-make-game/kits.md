# Kits: gameplay parts that are ready to use

A kit is tested gameplay (health and damage, pickups and keys, menus, ...) that a game adds with one
call instead of writing it. The files become the game's own; change them freely.

1. See what exists: `kit_list` (name, version, purpose, the version this project added).
2. Read one: `kit_info` with `name`, or after adding, `scenes/kits/<name>/kit.json`: purpose,
   parameters with defaults, messages in and out, events, what it needs, one example, cost.
3. Add it: `kit_add` with `name`. It writes scripts and prefabs to `scenes/kits/<name>/`, a
   test scene `scenes/kit-<name>.scene.json` and scenario tests `tests/kit-<name>*.test.json`,
   and records file hashes in `marionette.json`. Run `test_run`: the kit's tests must pass.
4. Use it in a scene under `scenes/`:
   - Ready parts: `prefab_instantiate` with `file` `kits/<name>/<part>.prefab.json` and `at`.
   - Parameters: the starting state in the copy's `ScriptInit`, as JSON text, e.g.
     `component_set` `ScriptInit` `{"data": "{\"health\":{\"max\":5}}"}`. Fields left out keep
     their defaults. Do not put them in `ScriptState`: that marks the script as started and
     `start` never runs.
   - Your own script (an entity has one `Script`): import the kit's library and pass messages
     to it first:

     ```ts
     import * as health from "../kits/health/health";
     export function start(self: Entity) { health.init(self); }
     export function onMessage(self: Entity, m: Message) {
       if (health.onMessage(self, m)) return;
       if (m.kind === "died") engine.emit("game_over");
     }
     ```
   - Who a part acts on is a tag (`player` by default): give the player `Tags`
     `{"tags": ["player"]}`.
5. Kits talk through messages (`damage`, `pickup`, `take`, `died`) and record events
   (`health.died`, `pickup.taken`, `lock.opened`): assert them in tests with `event`.

Menus (`menus`): add the screens you use with `prefab_instantiate`, copy the resources and
`ui.*` bindings from the kit's `kit.json` `needs`, set `play` to the game scene. Buttons are
widget panels; focus works with a pad. Restyle in `theme.ts`.

Platformer movement (`platformer`): `player.prefab.json` in a 2D scene (`PhysicsSettings` mode
"Dim2", `InputConfig` naming `kits/platformer/platformer.actions.json`). Numbers are
`self.state.platformer` in `ScriptInit`; 0 turns wall slide, wall jump or dash off. The kit
sets speed and gravity itself: keep the prefab's controller `speed` 30 and `gravity` 0. A game
that moves its own body (the platformer template) calls `step` from `move.ts` each tick.

Top-down and twin-stick movement (`topdown`): `player.prefab.json` in a 3D scene seen from
above, `InputConfig` naming `kits/topdown/topdown.actions.json`. Stick up and W are -Z. The body
turns so its local +Z points along the aim (right stick, or the pointer once it moves), so a
weapons kit gun on the same entity fires where the player aims. Keep the controller speed at
least the dodge speed (20 in the prefab). In your own script call `drive(self, pad())`;
`dodging(self)` says when to skip damage.

Cameras (`cameras`): `camera.prefab.json`, `mode` in `ScriptInit`; it watches the tag
`player`. Add `FrameInterpolation` so it is drawn smoothly. Shakes and cuts are messages.

Quests (`quests`): tag the log `quests`; any script calls `report("herb")`.

## Updating and checking

- `kit_status`: each file `untouched`, `edited` or `missing`.
- `kit_add` again updates: untouched files are replaced, a missing file comes back, an
  edited file is kept and the kit's newer version written beside it as `<file>.kit-new`.
  Merge it by hand, then delete it.

## Traps

- A scene outside `scenes/` cannot use the prefab copies as they are: their script paths
  start at `scenes/`.
- `kit.no_project`: the folder has no `marionette.json`; make the project first.
- The kit's events and messages are listed in its `kit.json`; do not read its scripts to
  find them.
