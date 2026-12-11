# 0693: Interact prompts kit

Date: 2026-12-11. Status: accepted (KIT-16). Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

## Decision

- The kit `interact` has `interact.ts` (a module for the player's own script: `init`,
  `update`, `nearest`), `interactor.ts` (the whole script for an entity that only interacts),
  `usable.ts` (the whole script for a thing that reacts by itself), `demo.ts` (the test
  scene's walking player), three prefabs (prompt, highlight, a usable box) and an input map
  with the action `interact` (E, pad West) and `move_x` for the demo.
- A thing is usable when it has the tag `usable`, a `Transform` and a collider. What it offers is its own
  script state `usable` (`verb`, `message`, `lift`, `enabled`), read as the read-only
  copy scripts already get of other entities. A thing with no script is offered with the
  player's defaults and only records the event. So any kit's entity becomes usable by a tag
  and a few keys in its `ScriptInit`: a mechanisms switch with `usable.message` set to
  `switch_toggle` is a lever without new code.
- The nearest usable thing is found each tick by a physics overlap of a ball of `reach` at
  the player, then measured between origins, skipping untagged, switched-off and disabled
  things; ties go to the lower id. Usable things therefore need a collider (doors, chests and
  levers have one). `scan: "tag"` looks at every tagged thing instead, for scenes without
  physics: each player then reads every thing's place each tick, which on a 4-core cloud CPU
  cost 29 ms p50 a tick for 100 players by 100 things against 5.5 ms with the overlap.
- The prompt is one screen `UiText` that follows the thing with `UiFollow`. Its text is the
  parameter `text` ("Press {key} to {verb}") with `{key}` written as the token
  `{bind:<action>}`. The renderer resolves the token from `BindingLabels`, which the host
  fills from the player's bindings and the device used last (decision 0510). So the
  simulation stores the same text whatever the binding, the state hash does not depend on it,
  and a rebind changes what is drawn at once.
- The highlight is one entity (a flat glowing disc) that the player's script moves under the
  nearest thing and switches off when nothing is near. The kit never writes to the usable
  things themselves.
- Using: a press of `action` sends the thing message `message` {by, verb} when it has a
  script, and records `interact.used` {target, verb, message}; a change of the nearest thing
  records `interact.near` {target}. `usable.ts` flips `on`, counts `uses`, records
  `usable.used`, and can be used once (`once`) or switch itself off (`hide`, a door).
- Everything the kit decides is in the player's `self.state.interact` (nearest id, the text
  and target shown), so saves, replays and hashes hold; prompt and highlight are written only
  when they change.

## Why

- Tokens already carry the binding to the screen (UI-5, INP-1); writing the label into the
  simulation would make the hash differ per player and break replays across a rebind.
- One prompt and one highlight entity per player instead of a component on every usable
  thing: no engine change, nothing added to other kits' entities, and a game restyles both by
  editing two prefabs.
- Messages and a tag keep the kit apart from the things it uses: the thing's own script
  decides what "use" means.

## Rejected

- Glowing the thing itself (`Emissive`): scripts cannot remove a component, so the thing
  would keep an extra component after the highlight leaves, and the kit would write into
  other kits' entities.
- Only the tag scan (no collider needed): measured five times slower at 100 players by 100
  things, since every check crosses into the engine for a place; kept as the option `scan`.
- A reach per thing: it must be read from every thing's state before the distance test,
  which is the cost above; the player's reach serves.
- A world canvas prompt: `UiFollow` already keeps a screen node over a world point, at a
  readable size from any distance.

## Consequences

- Scenario tests (`test_run`) have no bindings host, so a prompt drawn there shows the raw
  token. The kit's images are drawn by a Rust test (`--test kits`,
  `rebinding_changes_the_interact_prompt`) with a host, as a window has.
- A pad shows its button as text ("X"); pictures wait for pad glyphs (AST-10).
- Positions are `Transform` translations: a usable thing that is a child of a moving parent
  is measured in its parent's space.
- Focus 2: `kit.json` is under 1.5 KB. Focus 3: the cost of 100 players among 100 things is
  in `kit.json`. Focus 4: the prompt has reference images at the shipped and the rebound
  binding.
