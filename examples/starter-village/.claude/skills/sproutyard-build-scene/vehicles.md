# Vehicles: cars on ray-cast wheels

Decisions 0473 and 0474. 3D only.

- **The car**: a dynamic `RigidBody` with a `Collider` (scale 1; size the collider instead),
  `Velocity`, `AngularVelocity` and `Vehicle`. Forward is -Z. Keep the collider clear of the
  ground: the wheels hold the body up. Give it a real mass (`density`; a round cuboid's
  rounded border adds no mass): about 1,000 kg for a car.
- **Wheels** (`Vehicle.wheels`, 1 to 16): `position` where the spring is fixed, in the body's
  own space; `radius`; `rest_length`; `steered`; `driven`. The wheel hangs `rest_length`
  below `position` at rest.
- **Feel**: engine and brake force in newtons per wheel; `max_steer` in degrees;
  `suspension_stiffness` per kg (a car sinks `9.81 / (4 * stiffness)` m at rest: 30 to 40),
  `suspension_damping` about a tenth of it, `suspension_travel`; `grip` (about 1.5; the
  most a wheel pushes, as a share of its load) and `side_grip` (0 to 1). Drag is the body's
  `linear_damping`.
- **Driving**: the actions `throttle` (-1 to 1; negative brakes at speed, reverses when
  nearly stopped), `brake` and `steer` (-1 left, 1 right); or a `VehicleInput` for AI drivers
  and countdowns, which replaces the actions while present.
- **Reading it**: `VehicleState` (`speed` forward in m/s, `steer`, `on_ground`, per wheel
  `suspension`, `spin`, `contact`).
- **Drawn wheels**: a child entity with a `Model` (axle along its X), `ChildOf` the car and
  `VehicleWheelPose { wheel }`: physics sets its `ChildOf` placement every tick (steered,
  spun, riding the suspension).
- A nearly still car stays put on slopes up to `grip`; released, it rolls downhill.
