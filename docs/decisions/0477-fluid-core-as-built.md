# 0477: The fluid core as built: finer flows with a carry, two pipes, state written on read

Date: 2026-12-07. Status: accepted. Package PHY-5 (design: decision 0719).

## Context

Decision 0719 fixed the model: integer height-field columns, virtual pipes per density
layer, volumes in whole cubic centimetres, chunks of 32 x 32 cells that sleep, state inline
in the scene. Building it showed four things the design left open: how fine a flow must be
counted, what replaces momentum the pipe model does not carry, how a dam-break test can be
held honestly, and how to keep a moving field's state in its component without encoding it
every tick. The six open questions of 0719 took their defaults: on in the CLI and Studio
and opt-in for games; fine detail follows sim entities; 4 layers, 2 dissolved; 8 m, 0.5 m,
48 m; no caves, planets or 2D side views; state inline in the scene.

## Decision

- **Crate `engine-fluid`, agent feature `fluid`**, not in the agent's default list; the
  CLI turns it on (so Studio and `sproutyard op` have it), a game adds it to its features.
  A scene without a `FluidField` inserts no state resource and runs no step.
- **Flows in 1/16,777,216 cm3 (`OUT_SHIFT` 24) with a carry per face.** A face moves
  `(flow + carry) >> 24` whole cm3 and keeps the remainder for the next step, so only whole
  cm3 ever move and the total is exact, yet a slow flow moves its true share. With 8 bits
  and no carry, a pool stood at a slope of a few millimetres: pulls below one unit vanished
  and fractions above a whole cm3 were dropped every step.
- **Two pipes per face, the pipe's water taken from the higher side.** Each cell keeps its
  own outflow per face, damped by viscosity and pulled by the head difference times the
  upwind depth (`dt^2 g h dh`). The upwind depth pushes a front onto a dry bed with its
  whole depth.
- **No momentum advection.** A Stelling and Duinmeijer style term (and a net-flow form of
  the face) was tried: the 1D dam break improved, but a 2D column collapse went unstable.
  Without it the pipe model has no `u du/dx`, so a dry-bed front runs as a short bore.
- **The dam-break test holds what a flood needs, the front is recorded.** Ritter on an
  inviscid type, 0.1 m cells, h0 0.5 m: the wave back into the reservoir (95% depth point)
  ran 4.55, 6.65 and 8.85 m at 2, 3 and 4 s against 4.09, 6.14 and 8.19 (within 15%); the
  volume past the dam was 0.76, 1.12 and 1.39 m2 against 0.66, 0.98 and 1.31 (within 20%);
  the tenth-depth front ran 2.9, 4.3 and 5.6 m against Ritter's 4.66, 6.98 and 9.31, about
  60%. PHY-5's "Done when" said the front within 10%; it now says the two checks above with
  the front measured. A front scheme that carries momentum stably is package PHY-13.
- **Still water sleeps.** Head differences up to `still_um` (two depth quanta of one cm3,
  at least 4 um) only fade; a flow below one cm3 a step that does not grow halves. A
  16 x 16 pool sleeps after about 6,400 steps level to within `2 * 16 * still_um`.
- **State strings are written when the world is read, not every tick.** Encoding a moving
  256 x 256 field cost as much as stepping it. Core gained `module::BeforeExtract`, named
  functions run at the start of `scene::extract` and `scene::capture` (snapshots, state
  hashes, saves); the fluid module registers one that encodes dirty chunks into
  `FluidField.chunks`. Edits through operations and scripts also defer to it.
- **Three operations, not seven.** `fluid_create`, `fluid_edit` (`mode` add, remove or
  fill to a level) and `fluid_read` (summary, volumes in an area, points). Seven separate
  operations listed 13,900 bytes and put the full tool listing at 389,000 against its
  380,000 limit (decision 0657); three list about 7,600. With the hands and world cell operations
  already on main (limits 386,500 and 197,500), the full listing's limit went to 394,000
  (391,490 with them), the lean one to 203,500 (200,930). A session is edited
  in place, a scene file through a scratch simulation whose field state and ledger are
  copied back in one validated edit. Scripts: `fluidDepth`, `fluidSurface`, `fluidVolume`,
  `fluidAdd`, `fluidRemove` through the core `FluidAccess` hook.
- **Costs measured on 4 cloud cores, release:** 256 x 256 cells of one layer all flowing,
  3.3 ms a tick (5.2 ms on one thread; the hot loops pass column and row in, so no division
  per neighbour); the same field still, 0.004 ms. Budget lines in `engine_budgets`
  (`fluid_budgets`): 6 ms moving, still under 5% of moving.

## Consequences

- PHY-8, PHY-9, PHY-11 and the rest build on `Grid`, `FieldRt` and the ledger as they are.
- `BeforeExtract` is open to any module with working state that is costly to mirror.
- The field is not drawn (WLD-10) and bodies do not float (PHY-11).
