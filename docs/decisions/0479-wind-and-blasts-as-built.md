# 0479: Wind and blasts as built: one core wind, a zone box, drag from the body seam, a request list for blasts

Date: 2026-12-09. Status: accepted. Package PHY-7 (design: decision 0719; seam: 0483).

## Context

PHY-7 asked for one wind that physics, grass, fluid gases and a weather module read without
depending on each other, volumes that change it, and blasts that push bodies the same way in
every run. Decision 0483 already gave physics a way to receive forces from other modules and
to list its bodies. Open questions: where `Wind` and blast requests live, how a body's push
is worked out, how scripts and tests ask for a blast, and what is saved.

## Decision

- **`Wind` is a core resource** (`engine_core::wind`): `direction` (scaled to length 1 by its
  check), `strength` in m/s, `gustiness` 0 to 1. Without it the air is still and nothing runs
  or hashes. `Wind::at(tick, dt, p)` is the one reading function: the steady wind times a
  gust factor of two `libm` sine waves that travel across the ground, so every reader (grass,
  gases, weather) gets the same bits and neighbours do not sway alike. A weather module
  writes the resource; nothing else sets it.
- **The push is quadratic drag.** `F = 1/2 rho Cd A |v| v`, `v` the air's velocity at the
  body's centre minus the body's velocity, `rho` 1.225, `Cd` 1.05, `A` the area of the body's
  joined collider box seen along `v` (an upper bound for round bodies, exact for an unturned
  box). Acceleration goes with `A / mass`: a light, broad body is blown faster. The force is
  capped so one step cannot take a body past the wind's own speed (`m |v| / dt`); without
  the cap a light body in a gale would overshoot and grow. It is handed over through
  `BodyForces`, so nothing is applied inside the solver and no Rapier call is made.
- **`WindZone`** (physics component): an axis-aligned box (`half_extents`, centred on the
  entity), `velocity`, `replace`. A body whose centre is inside gets `velocity` added to the
  wind, or instead of it with `replace`; of overlapping replacing zones the lowest scene id
  wins. Zones do not gust. Boxes only: a sphere or a fan cone is a later package if a game
  asks.
- **Blasts are a request list**, `Blasts { list }`, a resource in core like `SceneAdd`. A
  script (`engine.blast(at, radius, impulse, { falloff, lift })`, written through the
  existing resource calls) or the `physics_blast` operation appends; the wind system takes the
  list in `Stage::Logic` and turns each blast into impulses along the line from its centre
  to each body's centre of mass: `impulse` N s at the centre, falling to 0 at `radius`
  (`linear`, `sharp` squared, or `flat`), `lift` tilting the direction upward. Blasts are
  applied in the order asked, bodies in scene id order, so two runs agree. The list is
  empty at the end of every tick, so a save never carries one. `BodyForces` gained an
  `impulses` list for this; physics sorts it with `ExternalImpulse`s.
- **Why not `ExternalForce` components.** Writing a component per body each tick would add
  components to scenes and to every hash; the seam adds none.
- **Cost.** The system returns before probing when there is no wind, no zone and no blast
  (the whole cost of a scene that does not use it: one resource lookup and one query
  iteration over zones). With wind it is one probe pass and a few multiplications per body.
  It does not keep sleeping bodies asleep: a wind that pushes keeps them awake, as it should.

## Consequences

- Grass sway (WLD-4), fluid gases (PHY-12) and WLD-14's weather read `Wind::at`; WLD-14's
  "writes the global Wind" part waits for this to merge.
- No new field on an existing component; no scene hash changes without a `Wind` or
  `WindZone`.
- Wind pushes at the centre of mass: it never turns a body. Torque from a gust is left for
  when a game needs flags or kites.
- Not checked: a hardware run; wind on bodies with colliders added after load (they are
  probed when built like any body).

## Listing budget

`physics_blast` adds about 1,100 bytes to the tool listing: the `all` limit goes from 427,500 to
428,500 and `all lean` from 223,500 to 224,500 (`output_budget.rs`). A game skill page for
wind went into `physics-shapes.md` instead of a page of its own, because one more page put
`resources/list` over its 12,000 byte limit.
