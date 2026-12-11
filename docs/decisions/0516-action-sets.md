# 0516: Action sets

Date: 2026-12-11. Status: accepted. Roadmap package INP-5. Focuses: modularity (one optional
resource and one file in the input crate), limited context (a few lines in the controls page
of the scene skill), performance (one resource lookup per tick without it, no allocation
with it), graphics (not touched).

## Context

An action map is one flat list: every action listens all the time. One key cannot mean
"jump" while playing and "confirm" in a menu, and an open menu cannot swallow gameplay
input. Actions already have an optional `set` in the action map (decision 0510), used only
to check rebind conflicts inside a set; nothing said which sets listen.

## Decision

1. **The existing `set` is the set.** No new map field: an action's `set` names its action
   set for both rebind conflicts (decision 0510, unchanged) and listening. The map format
   keeps its fields.
2. **A new optional resource says which sets are active.** `ActionSets { active: [names] }`,
   registered by `InputModule` (`engine_input::sets`). A script switches with
   `engine.setResource("ActionSets", {active: ["menu"]})`; a scene may start with it.
   Without the resource every set is active, so a scene without it runs, hashes and records
   as before (no pinned hash changes).
3. **It is simulation.** A menu being open is game state that scripts and systems set, and
   it changes what every action reads, so it must be the same on every machine and in every
   replay: it is a registered resource and enters the state hash when present. It is not a
   per-player preference like bindings (presentation, decision 0510).
4. **The default set always listens.** Actions without a `set` are global (pause, pointer,
   screenshot). To let a menu swallow gameplay, put gameplay actions in a named set. An
   empty `active` list leaves only the default set; names no action uses are ignored.
5. **Gating is one pass after the values are computed.** Device values and press times are
   kept as they are; an action of an inactive set reads 0. So a key held through a switch
   releases the old action on the tick the switch is seen (a release in `ActionState`, and a
   0 in the recording), and the newly active action bound to the same key reads it on that
   same tick, with no fresh press needed. A switch made by a script during a tick is seen by
   the input stage of the next tick, in the original run and in a replay alike.
6. **Copies and direct actions follow their action.** A local player's copy
   `p<slot>.<action>` (decision 0515) follows its action's set, and so does a directly set
   action that the map names (a host or peer setting `jump` is swallowed by a menu too).
   Directly set actions the map does not name (`pointer.x`, `input.rebind`) always pass.
   A player's copy of a gated action that did not exist the tick before is left out rather
   than appearing at 0, because a replay, which has only the recorded changes, could not
   make it appear.
7. **Replays match.** The recording holds the gated values; a replay feeds them as directly
   set actions and gates them again under the same sets, which changes nothing. The test
   `a_recording_with_set_switches_replays_tick_for_tick` proves equal values and previous
   values on every tick across switches, a mid-press switch, removing the resource and a
   pad player.

## Alternatives

- A new `sets` table in the action map, or a set per binding: the map already has `set`
  per action, and a second copy would disagree with rebind conflicts.
- Actions of inactive sets left out of `ActionState`: the hashed key set would change with
  every switch, and a replay would have to recreate keys it never saw recorded.
- Requiring a fresh press after a set becomes active (so closing a menu with Space does not
  jump): needs per-action latch state kept and saved beside `DeviceState`. A game that wants
  it switches back to gameplay once the confirm key is released.
- A stack of sets (push "menu", pop it): a plain list is flatter, and a game keeps its own
  stack if it needs one.
- Presentation (a host-side filter): replays and lockstep peers would then disagree with
  the original run about what an action read.

## Consequences

- `ActionSets` is registered, so it is listed in the components reference.
- The roadmap text "rebinding conflicts are checked inside a set" was already true on main
  (decision 0510); this record adds only listening.
- Four focuses: modularity, a game takes action sets or leaves them with one resource;
  limited context, the controls page gains a few lines and nothing else to read; performance,
  without the resource one lookup per tick and no allocation, with it one map lookup per
  action and no allocation; graphics, not touched.
