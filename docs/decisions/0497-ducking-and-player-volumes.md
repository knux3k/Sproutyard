# 0497: Ducking and a player's volumes are presentation

Date: 2026-12-02. Status: accepted (roadmap AUD-2).

## Context

A duck rule lowers one bus while another has sounds playing ("music under speech"). Whether a
sound is still playing depends on its file's length and on voices the player followed or
stole, which the simulation does not know. A player's own volume sliders differ per person.

## Decision

- The duck amount is computed in the player each frame: a bus is triggered while any voice
  or music stem on the `when` bus, or on a bus under it, is sounding. The level moves toward
  1 over `attack` seconds and back over `release` seconds (0 = at once), and the bus gain is
  multiplied by `10^(-db * level / 20)` (`libm::powf`). In a mixdown the frame time is the
  tick, so the result is deterministic there; on a device it follows real frame time.
- It never enters the simulation or the state hash. `audio_mix` reports the rule and the
  bus chain gain; `audio_render` reports each bus's duck now and its maximum over the render.
- `Player::set_bus_volume(bus, volume)` is a person's setting (SHP-1 will fill it from a
  settings menu). It multiplies the bus gain in the player only.

## Alternatives

- A duck state in the simulation from `sound` events and guessed durations: wrong for loops
  that end early and for voices the player drops, and it would make volume a hashed value.

## Focuses

Modularity: rules are data on a bus. Tokens: one number per bus in reports. Performance: a
few multiplies per bus per frame. Graphics: none.
