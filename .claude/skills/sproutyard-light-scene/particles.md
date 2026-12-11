# Particles: fire, smoke, sparks, weather, bursts

A `ParticleEmitter` draws camera-facing particles worked out from game time alone
(decision 0282): nothing is stored, the state hash never changes, and one tick always draws
the same picture. Particles move with their entity. Optional parts are components of their
own on the same entity (REN-13); leave out any you do not need.

| Part | What it does |
| --- | --- |
| `ParticleShape` | `kind` Ball, Sphere (leaving outward), Box or Ring; `wrap` on a box keeps the field still in the world while the box follows a viewer (rain, snow), fading at the faces |
| `ParticleMotion` | `drag` (top speed `gravity / drag`), `noise` meters of slow wander at `noise_frequency`, `gravity_along_emitter` for "down" on round worlds |
| `ParticleSizeRange` | each particle's size times a random number in `min..max` |
| `ParticleCurves` | up to 8 colour keys and 8 size keys over the life (`at` 0 to 1) |
| `ParticleStretch` | streaks along the motion, `seconds` of travel long (rain, sparks) |
| `ParticleTrail` | a ribbon along each particle's own path, `segments` 1 to 32 |
| `ParticleFrames` | a sprite sheet of `columns` by `rows`, at `fps` or once per life |
| `ParticleBursts` | `count` particles at `tick` from `offset` (a splash, a puff); `rate` may be 0 |
| `ParticleDensity` | draws a `share` 0 to 1 of the particles; changing it never moves the ones kept |
| `ParticleLit` | lit by the scene's lights at the emitter (smoke, dust); leave glows unlit |
| `ParticleSoft` | fades over the last `distance` meters before a surface behind it, so smoke and fog cards meet the ground and walls without a hard line |

Recipes, with `start_color`/`end_color` in linear light (above 1 glows with `Bloom`):

- Rain: kind Box with `wrap`, `speed` 0, `gravity` 30, `drag` 3, `ParticleStretch` 0.03 s,
  `builtin:white`, blend Alpha. Snow: `gravity` 1.2, `drag` 1.5, `noise` 0.25 at 0.5,
  `ParticleSizeRange` 0.4 to 1.6. Put the box on an entity that follows the camera.
- Weather that comes and goes: animate `ParticleDensity.share`, not `rate` (a new rate
  moves every particle in the air).
- Smoke, dust or ground fog that touches the ground: `ParticleSoft` with `distance` about
  half the particle size. It costs a depth-only pass of the opaque models per view (none
  more when a `SeeThrough` surface is on screen); leave it off small sparks and rain.
- A spark or splash where something happens: add a burst to `ParticleBursts` with the current tick.
- Effects only the viewer should see (weather round the camera, a preview lamp): a Rust
  module adds them each frame with the particle and light draw hooks in
  `engine_core::particles`; they are not saved and not in the state hash.

Cost: one draw per emitter and per live burst; the GPU runs one vertex group per particle
slot (6 vertices, 6 per trail segment), live or not, up to 100,000 per emitter. The engine's
weather and effects example scenes show every part.
