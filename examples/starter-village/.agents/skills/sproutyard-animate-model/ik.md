# Reach, look and stand on the ground (inverse kinematics)

Add `AnimIk { chains, hips }` to an animated entity. Chains bend the blended pose (after the
`Animator` and `AnimOverlays`) every tick, in list order. Bone names come from `anim_clips`.

Every chain has all these fields: `name`, `kind`, `bones` (root first), `target` (an entity
id or `null`), `point` (a world point, or an offset from `target`), `pole` (a world point or
`null`), `axis`, `max_angle`, `weight` (0 to 1), `iterations`, `probe`.

| kind | bones | does |
| --- | --- | --- |
| "Reach" | upper, lower, end (e.g. `upperarm.l`, `lowerarm.l`, `hand.l`) | puts the end on the target; out of reach, a straight limb pointing at it. `pole`: where the elbow or knee points (`null` keeps the clip's bend) |
| "Look" | one or more, e.g. `chest`, `head` | turns so the last bone's `axis` (in its own axes, often `{0,0,1}`) points at the target, at most `max_angle` degrees from the clip (180: no limit) |
| "Chain" | two or more (tails, tentacles) | FABRIK, `iterations` passes (10 is plenty, 32 at most) |
| "Foot" | hip, knee, foot | finds the ground by a ray `probe` metres above and below the foot (0.4 for a person); the foot keeps the clip's height over it and lies on the slope |

- Feet on uneven ground: two "Foot" chains and `hips` set to the hips bone, which sinks so
  the lower foot reaches. The ground must have colliders (physics); the character's own
  capsule (its parent) is skipped.
- Put a "Look" that turns the chest before the "Reach" of an arm on it, or the hand misses.
- Fade a chain in or out by changing its `weight` (a script easing it over a few ticks).
- Load refuses a wrong chain with code `anim.ik_chain`, naming the chain and field.
- Check with `anim_pose`: the end bone's position equals the target within 1 cm.
