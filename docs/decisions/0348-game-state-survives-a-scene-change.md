# 0348: Game state survives a scene change

Date: 2026-12-06. Status: accepted.

## Context

`SceneChange` (decision 0176) replaces the whole world: a score, the lives left or the
level reached are lost with the old scene unless a game writes them to a save first. Unity
games keep such values on an object marked `DontDestroyOnLoad` or in a static; the engine
allows neither kind of hidden state (tick state is a registered component or resource, so it
is saved, hashed and sent to late joiners).

## Decision

- New built-in resource `GameState { data }` in `marionette_core::compose`: `data` is
  the text of one JSON object. Its value rule (run on every value read from JSON: scene
  files, operations, scripts) refuses text that is not an object or is over 1 MiB, and writes
  the object again in one canonical form (keys sorted, no spaces; empty text is `{}`), so two
  routes to the same values hash the same.
- After a scene change loads, the old world's `GameState` replaces whatever the new file
  holds. A new file's own `GameState` is used only when the old world had none, so a first
  level can carry the starting values. A failed change leaves the old world, its game state
  with it, as it was.
- The play session's input goes on across a change too. A new `Module::carry_over(old,
  new)` hook (default: nothing) runs after the new world is built; the input module moves
  its queued events, held devices and recording across, and the action values when the new
  scene has an action map. Before, a change dropped them, so scripted input and replays
  stopped at the first change and a held key was let go.
- Saved, restored and hashed like any resource; nothing reads it unless a game does, so a
  scene without it computes exactly what it did before.
- Scripts: `engine.game.get(key)` gives the value or `undefined`; `engine.game.set(key,
  value)` writes it, and `null` or `undefined` deletes the key. Both go through
  `engine.resource` and `engine.setResource`, so the value rule applies. Rust code uses
  `GameState::get` and `GameState::set`.

Rejected:
- Typed fields per game (a score field, a level field): every game would need a new type,
  and the engine has no place for game-named fields.
- A key and value list (`[{ key, value }]`): longer to write by hand and to read in an
  answer, with the same content.
- Carrying every resource across a change: a level's own settings (physics, lights) must
  come from the new file.

## Consequences

The drift hash and every pinned state hash stay the same: no existing scene has the resource,
and no pinned run feeds input across a scene change. A recording or input file that does now
reaches the second scene.
A `get` parses the whole object; game state is meant for a few hundred values, not bulk data
(that belongs in components). Entities that survive a change are not part of this decision
(see 0349, open question).
