# 0473: Vehicles with ray-cast wheels

Date: 2026-12-10. Status: accepted. Package PHY-3. Focuses 1 (modularity), 3 (performance).

## Context

The racing proof game drives a kinematic character shaped like a car: its script keeps speed
and heading itself, so there are no wheels, no suspension and no grip, and nothing tips,
slides or bounces. Games need a vehicle model (Unity's `WheelCollider`, Unreal's Chaos
vehicles). Rapier 0.36 ships `DynamicRayCastVehicleController`, a port of Bullet's
`btRaycastVehicle`: wheels are rays from the body, each with a spring and damper, and
impulses for drive, brakes and grip.

## Options

1. Rapier's ray-cast vehicle on a dynamic body. Cheap (one ray per wheel), plain Rapier
   code under `enhanced-determinism`, and its result only depends on the body.
2. Wheels as dynamic bodies on joints. Closer to real tyres, but four more bodies and joints
   per car, stiff joints that need small steps, and a much higher cost per vehicle.
3. Our own tyre model (Pacejka curves). A second solver beside Rapier's, against 0310.

## Decision

Option 1, opt-in through new components (3D only; a 2D scene ignores them):

- `Vehicle { wheels, engine_force, brake_force, max_steer, suspension_stiffness,
  suspension_damping, suspension_travel, grip, side_grip, throttle, brake, steer }` on an
  entity with a dynamic `RigidBody` and a `Collider`. `wheels` is a list of
  `VehicleWheel { position, radius, rest_length, steered, driven }` (1 to 16), placed in the
  body's own space, unscaled. Forward is -Z and up +Y, as for characters. Air drag and
  rolling resistance are the body's `linear_damping`; no field of its own.
- Inputs: three action names, or a `VehicleInput { throttle, brake, steer }` that replaces
  them while present (AI drivers, a countdown that holds the brakes), as `CharacterInput`
  does for characters. A negative throttle above 0.5 m/s forward brakes instead of pushing
  backwards (every racing game does this; an AI driver would otherwise write it itself).
- `VehicleState { speed, steer, on_ground, wheels: [WheelState { suspension, spin, contact }] }`
  is written by physics every tick and is hashed.
- The controller is built afresh every tick from the components: Bullet's model keeps no
  state between steps that a result depends on (only the drawn wheel spin, kept in
  `VehicleState`). So no controller goes into the snapshot, the physics snapshot format is
  unchanged, and a restored run continues bit for bit.
- It runs inside the physics tick just before Rapier steps, after scripts, forces and
  impulses: the wheels' impulses change the body's velocity and the step moves it.
- Wheel rays meet what the body's `CollisionLayers` touch, never a sensor, never the
  vehicle's own body (its parts included). They do not treat one-way colliders specially.
- Two corrections to Bullet's model, both because a parked car crept:
  1. Gravity is added in the step, after the wheels' friction: a braked car on a slope
     gained `g·sin·dt` every tick and crept. The wheels see the velocity the body will move
     with: plus the part of gravity along the ground (across the body's up) that the step adds
     before it moves the body, `(n + 1) / 2n` of the step's pull for Rapier's `n` substeps.
     The part along up is left out, because the dampers would read it and soften the
     springs.
  2. Bullet solves each wheel's friction alone, so a slide is only partly stopped each tick:
     a car parked across a slope slid sideways a centimetre a second. Below 0.1 m/s along
     the ground, with more than half its wheels down, a vehicle is held like tyres at rest:
     the slide across it (and along it while braked and not driven) is cancelled so that
     the step leaves it still, as long as the slope is within `grip`. Measured: no movement
     in 10 s on 5, 10 and 15 degree slopes, up them and across.
- A vehicle whose body sleeps and gets no input is not woken.

Deterministic: Rapier's own controller and plain arithmetic in scene id order; the drawn
wheels' angles use `libm`.

## Consequences

- Scenes without `Vehicle` hash as before: the drift hash and the proof games are unchanged.
- Cost: one ray per wheel and a few impulses; 50 cars of four wheels driving at once are
  in `engine_budgets.rs` (`vehicle_budgets`).
- The model is an arcade-to-sim middle ground: no gearbox, no differential, no tyre heat.
  Those are kits on top (KIT-19 for driving feel).
- Focuses: modularity (opt-in components, the 2D build untouched, one call in the backend
  into a new file), performance (rays only, no extra bodies), limited context (one
  component a scene needs, documented in the build-scene skill page).
