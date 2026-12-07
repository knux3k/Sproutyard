# 0457: Feet find the ground through the ray hook; the hips sink for the lower foot

Date: 2026-12-07. Status: accepted. Package ANI-4.

## Context

A walk made on flat ground floats a foot over a step and sinks one into a slope. Placing
feet needs to know the ground, and the animation crate must not depend on physics.

## Decision

- A `Foot` chain asks the ray hook in core (`RayCaster`, which physics offers in its `init`)
  for the ground under the clip's foot: a ray along the entity's down axis from `probe`
  metres above the plane the entity stands on to `probe` metres below it. Sensors are
  skipped, and so is the entity's parent (the capsule of a character controller) or, with
  no parent, the entity itself.
- The foot keeps the height above the ground the clip gives it (so a lifted foot in a walk
  stays lifted), then turns by the shortest arc from the entity's up to the ground normal.
- With `AnimIk.hips` naming a bone, the hips first move down by the lowest ground found
  under any foot (times that chain's weight), never up: a foot on lower ground then still
  reaches, and a foot on higher ground bends its knee.
- No ground within the probe, no ray hook (a scene without physics), or the load-time pose
  before physics has stepped: the foot keeps the clip's place.

## Consequences

- A character controller can stand on stairs and slopes with the capsule where physics puts
  it and the legs following the ground; the capsule's height above a step stays physics'.
- One ray per foot per tick: about 0.3 microseconds each on cloud cores with a few
  colliders; scenes with many characters pay for it in the physics query, not in the solve.
