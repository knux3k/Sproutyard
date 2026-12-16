# 0758: Pad rumble from hand feedback

Date: 2026-12-16. Status: accepted (INP-6 pad rumble part). Focuses 1 (modularity), 2 (limited
context).

## Context

A `Hand` with a pad source gets `HandFeedback` (touch, grab, release, strain, impact, gesture).
The headset module turns a tracked hand's feedback into haptic pulses; a pad hand's went
nowhere. INP-4 (decision 0515) made rumble an event, `rumble`, that the window host plays.

## Decision

A system in the hands module (`rumble.rs`, after the hands and gesture steps in both the normal
and the paused pass) reads the step's `HandFeedback` and logs one `rumble` event per player with
the strongest `low` and `high` motor and the longest time among that player's pad hands. It is
the event a game's `RumbleRequest` makes, so the host, headless runs and replays need nothing
new. The strengths are a table (`rumble_for`): a touch is a short light tick, a grab a short
medium one, strain and impact scale with their strength. The player is the `<slot>` of the
hand's first action named `p<slot>.`, else 0.

## Rejected

Writing `RumbleRequest`: it is a hashed resource, so a scene with pad hands would change its
state hash. The event log is not state.

## Consequences

Scenes, hashes and recordings are unchanged; the event log of a pad hand gains `rumble` events
(detail `from: "hand"`). Mouse hands add none. The feel on a real pad is OWN-8.
