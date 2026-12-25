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

## Feet that step by themselves (`AnimGait`)

For bodies with no walk clip for their shape: any number of legs (up to 8), any leg length,
any stance from all fours to upright. The game moves the entity (a script, a kit, physics);
`AnimGait` works out where and when each foot steps and plants it on the ground through the
ray hook (add physics and a ground collider; without them the ground is the entity's plane).

1. List the bones: `anim_clips` with `asset`.
2. Add `AnimGait` to the entity with its `Animator` (an idle clip, or none, gives the body's
   shape; the gait moves hips, spine and legs):
   - `legs`: per leg `bones` (upper, lower, end: hip, knee, foot or shoulder, elbow, hand),
     `pair` (0 the front pair; the highest number is the back pair) and `side` (negative
     for one leg of the pair).
   - `hips` (moved for height, rolled into turns), `spine` (turned for the stance; empty
     keeps the clip's pitch), `forward` (the model's forward, usually +Z).
   - `stance`: 0 every pair carries; to 0.8 the front carries less and the front rises as
     far as its feet still reach; past 0.8 front legs hang and swing as arms; 1 upright.
   - `weight` 0 to 1 (heavier: longer contact, lower hips), `probe` (metres the ray looks).
3. Do not also list the same legs as foot chains in `AnimIk`. A look or reach chain
   still runs after the gait.
4. Check: `AnimGaitState` (read it with the component operations) has the gait (Stand,
   Walk, Trot, Run, chosen from speed over leg length), the stride phase and per foot
   whether it is planted and where. `anim_pose` gives foot bones in the world.

The engine's example scene knight-gait has a knight moved round a circle by a script, with
its arms as the front pair at stance 1. Decisions 0836, 0837.
