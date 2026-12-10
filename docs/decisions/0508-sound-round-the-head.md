# 0508: Sound placed round the head for headsets

Date: 2026-12-10. Status: accepted (roadmap AUD-9).

## Context

Direction was left and right panning with a low-pass behind the listener (decision 0075).
In a headset, above, below and in front sound alike. Measured head responses would place
sound best, but they are data sets with licences of their own and a convolution per voice.

## Decision

- **Scene data opts in.** Component `SoundHead { radius, near_field }` on the listener's
  entity (a new component beside `AudioListener`, so no existing scene changes). No system
  reads it; the player does.
- **The machine chooses.** Player setting `audio.direction`: `auto` (default: round the head
  while a headset reports the head through `Player::set_head`, panned otherwise), `pan`,
  `head` (headphones). `Player::set_direction` from Rust; `audio_render` reads it from the
  settings file. Presentation only: never in the state hash.
- **A model head, not a data set.** Per real voice that follows an entity, computed each
  frame from the source's direction in the head's frame (libm only, so mixdowns hash the
  same everywhere):
  - delay between the ears by Woodworth's formula, `r / c (theta + sin theta)` (0.66 ms for
    an 8.75 cm head), on the far ear, read from a delay line between samples;
  - head shadow per ear by the spherical head model of Brown and Duda (1998): a first-order
    shelf turning over at `2c / r`, its treble share from 2 (facing the source) to 0.1 (150
    degrees away), ears 10 degrees behind the sides;
  - the outer ear: treble from straight behind down to a quarter (front and back differ at
    the same delay), and one notch for both ears from 6 kHz (40 degrees down) to 10 kHz
    (40 up), -15 dB at and below the horizon, fading out by 60 degrees up;
  - near field: inside 1 m the near ear up to twice as loud and the far ear down to half, by
    how far to the side the source is (`near_field` scales it).
  The voice is centred in kira and a second effect on its own track (after the gain stage of
  decision 0495) makes the two ears. Every cue glides over the player's 30 ms, so a turning
  head gives no steps.
- **What stays panned.** Point one-shots (no entity, so no position after the tick) and
  `SoundField`s (they are all round inside their radius). A stereo sound is heard as its
  mono mix while placed round the head.
- **Switching.** A voice whose track is of the other kind fades out and starts again on the
  right kind of track where its clock is (the wake-up path of decision 0506).

## Alternatives

- Measured responses (a public data set, convolution): better localisation, but a licence to
  carry, a data file to ship and tens of times the cost per voice. A later package can swap
  the cues for one behind the same setting.
- Head model always on with a `SoundHead`: on speakers it sounds wrong (crosstalk), so the
  player decides, and `auto` follows the headset.
- A field on `AudioListener`: changes the hash of every scene with a listener.

## Focuses

Modularity: one component and one setting, off unless both ask. Tokens: one page in the VR
skill. Performance: per voice a notch, two one-pole shelves and a delay line on the mixing
thread (budget test `sound_round_the_head_budget`: 48 voices under a tenth of a core), a few
`libm` calls per voice per frame on the player's thread, nothing on the tick. Graphics: none.
