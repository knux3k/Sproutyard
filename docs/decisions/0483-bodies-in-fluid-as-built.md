# 0483: Bodies in fluid as built: a probe seam, eight points, a stateless ring level

Date: 2026-12-09. Status: accepted. Package PHY-11 (design: decision 0719; core: 0477).

## Context

Decision 0719 asked for dynamic bodies that float, drift and push fluid aside, and for
static `FluidVolume` boxes for games that only need a pool. The fluid crate may not depend
on the physics crate (games pick either alone), and physics forces must enter between
steps, never inside the solver. Building it left four questions: how fluid learns about
bodies, how a body's submerged part is found, how displacement stays exact and stateless,
and what save and load must carry.

## Decision

- **A core seam, fn pointers.** `engine_core::bodies`: physics inserts
  `BodyAccess { probe }`, a plain function that fills a `Vec<BodyProbe>` for every dynamic
  3D body (id, centre of mass, velocity, spin, mass, gravity times its scale, volume of its
  colliders, eight sample points, half height and half footprint). Fluid writes
  `BodyForces { forces }` (id, force, torque); physics adds them to its per-step pushes in
  `gather`, sorted with the rest. No trait objects; either crate runs without the other.
- **Eight points.** The colliders' joined box is split in octants; each octant centre,
  turned with the body, carries an eighth of the volume. The share of a point that is wet
  is the overlap of its vertical span (the body's height) with each layer of the column
  under it, so a crate settles smoothly instead of stepping cell by cell. Each part gets
  buoyancy `-rho V g` per layer and drag `drag rho V (v - flow)` (flow from the cell's
  outflows, 0 vertically), applied at the point, so a tilted body rights itself. A spin
  drag in proportion to the wet share slows turning. `BODY_DRAG` and `SPIN_DRAG` are 1.
- **Displacement, stateless.** In fields of cells of 1 m or less (`DISPLACE_CELL_MM`) a
  body's submerged volume, measured against the level of the wet cells in a one-cell ring
  around its footprint, is added to the heads of the cells it covers (`Grid::disp`, whole
  micrometres, by covered area). It is worked out again each tick from the bodies, never
  stored: no fluid is created (volumes stay exact), the water around rises because the
  raised head pushes it out, and a save needs nothing new. Under a body that has pushed all
  fluid aside, the column is the ring level, so the body still floats.
- **Bodies in volumes.** `FluidVolume { size, density, drag, flow }` is an axis-aligned
  box at the entity's translation; fields win over volumes, lower id first.
- **Opt-outs and swimmers.** `FluidIgnore` drops a body from the probe list. `FluidSwim
  { swim_depth, depth, swimming }` is written each tick from the fluid at the entity's
  translation; the game decides what swimming does.
- **Order.** `body_tick`, `fluid_tick`, `swim_tick` chained in `Stage::Logic`: forces from
  this tick's water reach this tick's physics step.
- **Save and load.** Nothing new is saved. A body's velocity lives in the physics
  module's snapshot bytes, so continuing exactly needs the full save (`Sim::save_state`),
  as for every physics scene; scene text alone restarts bodies at rest.

## Measured (cloud Linux, 4 cores)

A 1 m crate of 600 kg/m3 in a `FluidVolume` sinks 0.587 m (0.6); one of 500 kg/m3 in a
field sinks 0.5001 m (0.5) and raises a 36 m2 pool 13.88 mm (13.89); a dropped crate's
wave reaches the side 0.128 m high; a 300 kg/m3 float drifts down a river and keeps its
lane; two runs and a save, load and continue give the same bytes. A whole tick with 200
crates afloat in a 64 by 64 field: 1.4 to 2.1 ms (budget 3), the body pass about 0.1 to
0.3 ms of it. `fluid-floats` (stability mode): p99 0.49 ms, 319 allocations a tick (the
same crates ignored: 312; physics keeps floating bodies awake).

## Not done

Bodies in fine tiles wait for PHY-9; 2D physics bodies are not probed; the column under a
point is the field's, so a body in a cave or under a bridge is not modelled (no caves,
0719); bodies do not push fluid sideways by moving (only by their submerged volume).
