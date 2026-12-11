# 0499: Reverb zones blended at the listener into one reverb

Date: 2026-12-10. Status: accepted (roadmap AUD-4).

## Context

The mixer (decision 0496) gives each bus an optional reverb send, fixed when the bus is first
seen. A room's sound depends on where the listener stands, not on which bus a sound is on,
and a scene without an `AudioMix` had no reverb at all.

## Decision

- **Scene data.** New component `ReverbZone { size, fade, decay, wet }` on any entity: a box
  of `size` metres centred on the entity and turned with it, fading out over `fade` metres
  outside. `decay` is the time to fall 60 dB (0.1 to 10 s), `wet` the send level 0..1.
  No system reads it; the player does, so the simulation, its hash and its log are unchanged.
- **One reverb for the listener's space.** Each frame the player weighs every zone that is on
  by where the listener is (1 inside, falling linearly to 0 over `fade`), in scene id order.
  The decay is the weighted mean; the send level is the weighted mean scaled down where the
  weights sum below 1, so it fades to nothing at the edges. `space_at` is that formula.
- **The send.** The first time the world has a zone the player makes one send track: a linear
  gain stage (decision 0495, wet times 2 to make up Freeverb's 0.015 input scale), then
  kira's reverb fully wet with damping 0.3. Its feedback is `10^(-3 * 1356/44100 / decay)`
  (one pass round the middle comb), computed with `libm` and set at once when it moves.
  Voices of spatial sources (`SoundSpatial`) started while the send exists send to it after
  their own gain and filter, so a far or occluded source rings less. Voices started before
  the first zone stay dry; music and plain sources stay dry.
- **Reports.** `audio_mix` and `audio_render` give `space { decay, wet, zones }` when the
  world has zones.

## Alternatives

- Steer the buses' own reverbs: needs an `AudioMix`, and changing a bus's send level is a
  change to the game's mixer settings rather than to where the listener stands.
- The loudest zone only, or a priority: hard switches at shared walls; the blend with a fade
  covers doorways. A priority field can be added later as a new component.
- Convolution with measured rooms: data to license and ship, far more cost per frame.

## Focuses

Modularity: one component, nothing made without it. Tokens: a skill page, two short fields
in reports. Performance: one reverb on the mixing thread for the whole scene (budget
`sound_space_budget`), one query a frame on the player's thread, nothing on the tick.
Graphics: none.
