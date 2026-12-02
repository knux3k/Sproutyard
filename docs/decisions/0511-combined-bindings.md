# 0511: Combined bindings (modifiers, hold, double tap)

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance).

## Context

A binding was one input times a scale. Games need Ctrl+S, "hold E to use" and "double-tap W
to dash", and players rebinding them expect the option to stay with the slot (roadmap INP-1,
item 4).

## Decision

- Three optional fields on a binding in the action map and the player's bindings file:
  `modifiers` (inputs that must be held, past 0.5), `hold_ticks` (the input counts once held
  that many ticks), `double_tap_ticks` (the input counts while held, when this press started
  at most that many ticks after the previous press started). A binding has at most one of
  the last two (`input.map` otherwise). Absent fields serialize as before, so existing maps
  read and write the same text.
- Evaluated in the input stage from device events, in ticks, so they are deterministic and
  need no clock. The press start ticks live in `DeviceState` (module save bytes, never
  hashed) and are kept only for inputs that a hold or double-tap binding reads: a game
  without such bindings saves the same bytes as before.
- A rebind replaces the slot's input, modifiers and scale and keeps its hold and double-tap
  options (decision 0510). A modifier held during a capture becomes a modifier of the new
  binding.
- An optional `set` on an action names its action set for rebind conflicts (decision 0510).

## Consequences

- The cost is one map lookup per device change of an input, plus a few compares per timed
  binding per tick: nothing measurable next to the per-tick action sum.
- A modifier binding does not hide the plain binding of the same key: Ctrl+S also presses an
  action bound to S. Games that need otherwise use different keys or action sets.
- Proof: unit test `modifiers_hold_and_double_tap_gate_a_binding` in `marionette-input`;
  stability mode `input-rebind` (random input over all three kinds).
