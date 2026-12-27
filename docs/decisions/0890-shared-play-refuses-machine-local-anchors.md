# 0890: Shared play refuses world-cell anchors on a camera

Date: 2026-12-24. Status: accepted. On decisions 0377 (world cells), 0375 (tiled ground) and
0210 (lockstep). Focus 1 (modularity: a generic check a module adds), focus 3 (lockstep
stays identical).

## Problem

Tiled ground with `follow_cells` loads the tiles under the world cells, and a stroke over a
tile that is not loaded is refused (`terrain.tile_unloaded`). In lockstep every machine must
make the same choice. The cells are a pure function of `StreamAnchor` positions and the tick,
so this holds as long as every anchor is simulated state. A two-peer test (eight players over
1 km, a dig at each and one where nobody stands) agrees on every dig and every hash. But an
anchor on a camera follows one machine's own view: with one, the same dig went through on one
peer and was refused on the other. The state hash caught it from the first tick, but nothing
stopped it, and the anchor docs only said "never on the presentation camera".

## Decision

- `Module::check_shared(world)` (default: no problems): the problems that would let this
  machine's world drift from the others. `Sim::begin_shared` puts the runtime marker
  `SharedPlay` into the world (never saved or hashed) and runs every module's check.
  `engine_net::sim::apply_frame` calls it on the first frame a world sees, which covers host,
  client, rollback and a restored joiner.
- The world cells module refuses a `StreamAnchor` on an entity with a `Camera` (a headset's
  head carries one) with `cells.local_anchor`, at that first frame and on a live edit in
  shared play.
- A run on one machine never makes these checks: single-player games may still anchor on
  the camera. No example or starter scene anchors a camera.

## Rejected

- Refusing a camera anchor everywhere: breaks single-player games that stream around the
  view, which is fine there.
- Making a far dig load its tile instead of refusing it: a separate, larger change, planned
  only when a game asks for far ground changes.

## Proof

`engine-terrain --test shared_digs` (2): two peers in shared play agree on all nine digs and
every hash. Without the check a camera anchor on one peer splits the middle dig. Shared play
refuses that world naming the camera, and alone it runs the same. `engine-net --test
shared_checks`: the first frame refuses, the checks run once, and again after a restore.
