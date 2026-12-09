# Wind and blasts

Decision 0479. All opt-in: a scene with no `Wind`, `WindZone` or blast behaves as before.

- **Wind of the scene**: resource `Wind { direction, strength, gustiness }` (direction is
  scaled to length 1; `strength` in m/s, a breeze 5, a gale 20; `gustiness` 0 steady to 1
  from none to twice the strength). Every dynamic body is pushed by drag: acceleration goes
  with exposed area over mass, so light, broad things blow away first and heavy ones barely
  move. Bodies are pushed at their centre; they are not turned.
- **Wind zones**: component `WindZone { half_extents, velocity, replace }`, an axis-aligned
  box at the entity's translation. Bodies inside get `velocity` (m/s) added to the wind, or
  instead of it with `replace` (lowest scene id of overlapping replacing zones wins).
- **Blasts**: `engine.blast(at, radius, impulse, { falloff, lift })` in a script, or the
  operation `physics_blast` on a session. Bodies whose centre is within `radius` get
  `impulse` N s at the centre away from `at`, less toward the edge (`falloff` `linear`,
  `sharp` or `flat`; `lift` tilts the push upward). Applied in the next physics step, bodies
  in id order, blasts in the order asked.
- Other code reads the wind with `engine_core::wind::wind_at(world, point)` or
  `Wind::at(tick, dt, point)`; a weather module writes the resource.
- Example `examples/wind.scene.json`, stability mode `wind`.
