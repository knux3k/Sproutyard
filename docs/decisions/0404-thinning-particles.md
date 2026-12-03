# 0404: Thinning an emitter without moving its particles

Date: 2026-12-03. Status: accepted. Focuses 3 (performance), 4 (graphics). Roadmap package
REN-13.

## Context

Particle `n` starts at `n / rate` (decision 0282), so a change of `rate` gives every live
particle a new start time and the whole field jumps. Weather that thickens over seconds,
smoke that follows load, and a quality setting that thins an effect all need a count that
changes smoothly.

## Decision

Optional `ParticleDensity { share }` (0 to 1). The vertex stage keeps particle `n` when a
hash of `n` and the seed (a stream separate from the particle's own random numbers) is below
`share`, and skips it otherwise. A kept particle is the same particle at every share, so a
growing share only adds particles and a shrinking one only removes them; the same tick still
draws the same picture. Bursts are thinned the same way.

## Alternatives

- Changing `rate` with a time offset that keeps the newest particle in place: the older
  ones still move.
- Fading opacity: pays for every hidden particle and looks like a fade, not fewer drops.

## Consequences

A skipped particle still costs its slot in the vertex stage, so `rate` should be near the
most the effect needs. Test: `thinning_never_moves_a_kept_particle`.
