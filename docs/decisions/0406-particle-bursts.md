# 0406: Particle bursts at a chosen tick and point

Date: 2026-12-03. Status: accepted. Focuses 4 (graphics), 1 (modularity). Roadmap package
REN-13.

## Context

A spark where a tool touches, a splash where something lands and a puff where something is
built start many particles at one moment and place. A stream emitter cannot do that.

## Decision

Optional `ParticleBursts { bursts: [{ tick, count, offset }] }`. Every particle of a burst
starts at game time `(tick + 1) * dt`: a system running during tick `k` reads
`SimClock.tick == k`, and the state after that tick is at `(k + 1) * dt`, so a burst written
"now" starts with the tick that wrote it. A burst uses the emitter's shape, speed and look,
starts from `offset` in the entity's axes, and has its own random pattern (the seed mixed
with its tick). Each live burst is one more instanced draw of `count` slots; it ends when
its particles die. Only the newest 32 live bursts are drawn. `rate` may be 0 for an emitter
that only bursts.

Bursts the simulation decides are world state (they are part of the scene and the hash,
and they replay). Bursts only the viewer should see come from a view-only emitter
(decision 0407).

## Consequences

Old bursts stay in the component until the game removes them; they cost nothing once dead
except a comparison per frame. Test: `bursts_start_at_their_tick_and_offset`.
