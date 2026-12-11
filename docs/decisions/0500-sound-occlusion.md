# 0500: Occlusion by rays from source to listener, in the player

Date: 2026-12-10. Status: accepted (roadmap AUD-4).

## Context

A sound behind a wall played as if the wall were not there. The audio crate must not depend
on physics; core offers rays through `RayCaster` and, with cell positions, `CellRayCaster`
(decision 0379), which physics fills.

## Decision

- **Scene data.** New component `SoundOcclusion { db, lowpass_hz }` on a source: behind a
  wall it is `db` lower and its low-pass closes to `lowpass_hz` (needs `SoundSpatial` for the
  filter; the level drops either way).
- **Presentation, not simulation.** The player casts the rays each frame. Results are not in
  the state hash or the `sound` log, so saves, replays and old scenes are unchanged, and a
  windowed frame and a mixdown tick run the same code.
- **The ray.** From the source toward the listener, through `engine_core::frame::raycast`,
  skipping sensors. A hit counts as a wall unless it is the listener's own body (the
  listener's entity and those it is a child of, `listener_body`) or something a module calls
  a moving body or agent through `HitKinds`; those are looked past, up to four hops. Hits
  within 5 cm of the ear are ignored. Without a ray caster nothing is occluded. A source is
  either behind a wall or not; the amount glides over 0.15 s, the cutoff geometrically.
- **The cap.** At most 16 rays a frame. Half of them serve every occluded voice in turn, so
  each is checked every `ceil(n / 8)` frames, and new voices take the rest: their first
  answer is used at once, so nothing starts loud behind a wall. Far silent voices are
  checked when they are heard (decision 0506). Occlusion counts in the voice ranking.
- **Reports.** `audio_mix` gives `occluded` per source with the component (rays for at most
  64); `audio_render`'s voice counts give `occluded` (now) and `rays` (in all).

## Alternatives

- Rays in a tick system with results in a component: hashed and saved, so a change in the
  ray cap or rule changes every replay; and the log's gain would differ after a load until
  rays caught up.
- Several rays per source for partial occlusion, or wall thickness: more cost per source; the
  glide already softens edges. Possible later behind the same component.
- Ray from the listener: a camera inside its character's capsule is inside a collider.

## Focuses

Modularity: core's ray hook only, no physics dependency. Tokens: one field in reports.
Performance: at most 16 rays a frame whatever the scene (budget `sound_space_budget`: 64
occluded sources), a little filter work already in each voice. Graphics: none.
