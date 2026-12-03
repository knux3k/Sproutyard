# 0403: Particle parts as optional components, still stateless

Date: 2026-12-03. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity),
2 (tokens). Roadmap package REN-13.

## Context

`ParticleEmitter` (decision 0282) draws particles from a closed formula of game time: one
start shape (a ball), a cone of directions, straight flight plus world gravity, and a start
and end colour and size. Weather and effects need more: a box to start in that follows a
viewer, streaks, trails, wander, drag, sizes that differ, colour over a life, sprite sheets,
lighting, and "down" that is not the world's -Y on a round world. Adding fields to
`ParticleEmitter` would change the hash of every scene that has one.

## Decision

Each part is its own optional component beside the emitter (`crates/marionette-core/src/particles.rs`):
`ParticleShape`, `ParticleMotion`, `ParticleSizeRange`, `ParticleCurves`, `ParticleStretch`,
`ParticleTrail`, `ParticleFrames`, `ParticleBursts` (decision 0406), `ParticleDensity`
(decision 0404) and `ParticleLit`. Every one only changes the formula the vertex shader
evaluates; nothing is stored or simulated.

- Motion stays closed form. Linear drag `k`: distance `(1 - e^(-k t)) / k` times the start
  speed, fall `g (t - that) / k`. Wander is two sines per axis with phases hashed from the
  particle's number, minus their value at birth. Gravity points along the world's -Y or,
  with `gravity_along_emitter`, the entity's own -Y.
- A wrapping box: the particle's position is taken back by the box's position and wrapped
  round its faces in the entity's axes, so the field stays still in the world while the box
  moves (rain round a walking viewer), and fades near the faces so nothing pops. A trail
  wraps with its head, so a ribbon never spans the box.
- Stretched particles lie along the motion seen from the eye, as long as the size plus the
  way covered in `seconds`. A trail draws `segments` quads through the particle's own past
  positions from the same formula: it costs vertices (6 per segment), not state.
- Curves: up to 8 colour and 8 size keys, sorted at load. Sprite sheets: `columns` x `rows`
  at `fps` or once per life, with a random start frame.
- Lighting is one value per emitter per frame, worked out on the CPU from the frame's suns,
  ambient or sky light and point and spot lights at the emitter, with a half-wrapped Lambert
  term for a card facing the camera. Per-particle lighting would bind the lights group into
  the particle pipelines while the light lists are being rebuilt (REN-1); per emitter is
  right for the smoke and dust it is meant for.
- The uniform per emitter grows from 256 to 768 bytes; random numbers for new parts are
  drawn after the five decision 0282 draws, so an emitter without parts keeps its exact
  pattern (the reference image `particles.png` is byte-identical).

## Focuses

Graphics: weather and effects without new passes. Performance: still one draw per emitter
(plus one per live burst) and no per-particle CPU work; a part that is absent costs one
branch per vertex. Modularity: a game can draw view-only emitters through hooks (0407).
Tokens: ten small components documented in one skill page.

## Limits

- Particles still move with their entity (except in a wrapping box); a ribbon behind a
  moving entity needs stored positions and is not done.
- No collisions; no sorting within an emitter; soft particles wait for REN-9.
