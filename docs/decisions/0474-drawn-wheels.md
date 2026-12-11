# 0474: Drawn wheels follow the vehicle

Date: 2026-12-10. Status: accepted. Package PHY-3. Focuses 1 (modularity), 4 (graphics).

## Context

A vehicle's wheels are rays (decision 0473); a game still has to draw wheels that turn with
the steering, roll and ride the suspension. The roadmap asked for wheel poses written to
child entities.

## Options

1. A list of entity ids in `Vehicle`, one per wheel. Every scene composer and copy would
   have to know to remap them, and an empty slot has no good value (a scene reference to
   id 0 is refused as dangling).
2. A component on the drawn wheel naming the wheel by number: `VehicleWheelPose { wheel }`
   on a child whose `ChildOf.parent` is the vehicle. The child already says whose it is, and
   copies and prefabs remap `ChildOf` as they always have.
3. Leave it to scripts. Every racing game would write the same code, and a script runs
   before physics, a tick behind.

## Decision

Option 2. After the wheels run, physics sets the child's `ChildOf.translation` to the
wheel's `position` lowered by its suspension length, and `ChildOf.rotation` to the steering
turn about +Y times the spin about the axle (+X), from `VehicleState`. The hierarchy then
places the child's `Transform` after physics, as for any child, so a drawn wheel is never a
tick behind its car. A model's axle is its X axis. A wheel number the vehicle does not have
leaves the child where it is. `ChildOf` is only written when it changes.

## Consequences

- A car with drawn wheels needs four child entities with a `Model` and this component; no
  script.
- `ChildOf` scales the placement by the vehicle's `Transform.scale`: give a vehicle scale
  1 and size its collider instead (the wheels' positions are unscaled too).
