# 0496: Mixer buses as a resource, one kira track per bus

Date: 2026-12-02. Status: accepted (roadmap AUD-2).

## Context

Every voice played on kira's main track; the only gains were `AudioListener.volume` and
`Music.volume`. Games need music, effects and voice groups they can turn down, mute, muffle
(under water, behind a menu) and send to reverb.

## Decision

- **Simulation data.** Resource `AudioMix { buses }`. A `Bus` has a name, a parent, volume,
  mute, low-pass and high-pass hertz, a reverb send, `pause_with_game` and an optional duck
  rule. `master` is the root (made with defaults when not listed); a bus whose parent is
  empty or unknown goes under it. New optional component `SoundBus { bus }` on an entity with
  `AudioSource` or `Music`; the `sound` event carries `bus`. Both are hashed scene data.
  At most 16 buses.
- **Absent `AudioMix`: nothing changes.** Voices go straight to the main track as before,
  so old scenes render the same bytes (the AUD-1 pinned hash still holds).
- **Player.** One kira sub-track per bus, nested like the buses, created in list order the
  first time the player sees a bus (its parent and whether it has a reverb send are read
  then; volume, mute, filters and send level follow every frame). Each bus track carries
  the `fx.rs` stage: linear gain, low-pass and high-pass (state-variable, `libm`
  coefficients, skipped while open), and on `master` a peak limiter. Voices and music stems
  play on a sub-track of their bus; an unknown bus name plays on `master`.
- **Limiter.** Instant attack, 100 ms release, ceiling 0.98: the envelope is at least each
  sample's peak and the gain is `ceiling / envelope` above it, so no sample leaves `master`
  above the ceiling. Only with an `AudioMix`, so old scenes are untouched.
- **Reverb send.** A bus whose `reverb_send` is above 0 when first seen gets its own kira
  send track: our gain stage (the send level) then kira's reverb at full wet. kira's reverb
  uses only arithmetic and `sqrt`, so renders still hash the same everywhere. Reverb zones
  are AUD-4.
- **Pause.** `pause_with_game` is stored; it pauses and resumes the bus with
  `TimeControl.paused` once CORE-1 exists; done in decision 0505.

## Alternatives

- Bus fields on `AudioSource`/`Music`: forbidden (new fields change every hash), and a group
  setting belongs in one place.
- kira's own volume and filter effects per bus: platform `powf`/`tan`, so renders would not
  hash the same across platforms (decision 0495).
- Rebuilding the track tree when a bus's parent changes: it would cut playing voices. The
  tree is fixed at first sight; a game sets its buses up at load.

## Focuses

Modularity: opt-in resource and component, no new crate. Tokens: `audio_mix` and
`audio_render` report buses in a few lines. Performance: one track and a gain multiply per
bus; filters cost only while closed. Graphics: none.
