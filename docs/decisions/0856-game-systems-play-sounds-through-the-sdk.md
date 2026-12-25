# 0856: A game's systems play sounds through engine-sdk

Date: 2026-12-24. Status: accepted. On decision 0850.

## Decision

- With `audio`: `SoundRequest`, `play_sound`, `stop_sound` (what scripts' calls do) and the
  sound components with the types their fields need. There is no feature-free seam: a game
  that plays sounds links the audio module.
- A request is logged as an engine event and is not simulation state, so a system may play a
  sound without changing the state hash. `play_sound` takes the whole world: a system that
  holds queries queues it with `Commands`.

## Proof

`crates/engine-sdk/tests/game_sounds.rs`: a system's request is logged and the hash is the
same as in a run without it.
