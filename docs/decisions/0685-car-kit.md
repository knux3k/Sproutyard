# 0685: Arcade car kit

Date: 2026-12-11. Status: accepted (KIT-19). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `car` is one script, `car.ts`, on a `Vehicle` body (PHY-3), plus a car prefab, a
  gate prefab and an input map (`throttle`, `steer`, `handbrake`). The `Vehicle` reads
  throttle and steering itself; the script adds drift, the chase camera, lap timing and an
  optional bot driver.
- A track is a ring of sensor gates named `gate0`, `gate1`, ... in driving order; `gate0` is
  the start and finish line. A gate counts only when it is the next one, so cutting across
  the infield or reversing over a gate counts nothing. The clock starts when `gate0` is first
  crossed; a lap is the ticks from one crossing of `gate0` to the next. Gates need no script.
- Drift is the handbrake held above `drift_speed` with steering above `drift_steer`: the
  script patches `Vehicle.side_grip` to `drift_grip` and `Vehicle.grip` to a share
  (`drift_traction`) of the car's own, and puts both back when any condition ends. Measured on
  the shipped car at 20 m/s with full lock: 14 degrees of slip with the defaults, under 1
  degree with `side_grip` 0.25 alone, and none at all with `side_grip` 0 (Rapier then applies
  no side force). Slip angle is where the car travels against where it points; the event
  `car.drift_end` carries its peak.
- The bot is pure pursuit through `VehicleInput`: it steers at the next gate and caps its
  speed by the turn after it. It is the kit's lap proof, a rival driver and the 100-car load.
- State lives in `self.state.car`; the chase camera is flown by the car's script (a camera
  entity named by `camera`, like the proof race's), so it needs no second script and a
  game with the cameras kit can set `camera` to an empty string and use that instead.
- Cost of cars on one oval is measured with cars on their own collision layer, so they do
  not hit each other (a crowd of bodies on one spot measures the solver, not the kit).

## Why

The racing template (TPL-6) needs a car that is fun on its own before it needs a track
generator: drift, camera and laps are the parts a player feels. Gates instead of a spline
keep the kit's data to named entities an agent can place with operations.

## Not decided

The recorded lap of the done-when is the bot's, pinned in ticks; a lap by a person's keys
has not been recorded (OWN-4).
