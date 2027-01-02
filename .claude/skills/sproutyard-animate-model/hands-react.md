# Hand poses and reacting bodies

## Fingers that hold what the hand holds

On an animated hand model (a `Model` with finger bones and an `Animator`, empty is fine) add
`HandPose`:

- `hand`: the entity with the hands module's `Hand` (mouse, pad or tracked: all the same), or
  `null` to drive it from this entity's `AnimParams` "grip" and "trigger" (0 to 1).
- `open`, `fist`, `point`, `pinch`: clips of the model, each read at its start ("" is the
  rest pose). `grips`: more clips that held things may ask for.
- `fingers`: `[{ "name": "index", "bones": ["index_1", "index_2", "index_3", "index_tip"] }, ...]`,
  knuckle first, a tip node last. Only these bones change.
- `fade` (seconds for a full change, 0: 0.1), `pad` (finger thickness in metres, 0: 0.008).

On a grabbable thing add `HandGrip { pose }` naming one of `grips` ("grip_ball").

| The hand | Fingers |
| --- | --- |
| holds something | its `HandGrip` pose (else `fist`), each finger stopped `pad` short of its collider |
| points at something grabbable in reach | 30 % toward that thing's grip |
| otherwise | `fist` = grip x trigger, `point` = grip x (1 - trigger), `pinch` = trigger x (1 - grip), `open` the rest |

- Make grip clips close tighter than needed: the collider stops each finger, from the knuckle
  out, so they wrap a bar or a ball. Without physics or a collider they close fully.
- The open pose must clear the object, or the finger that already touches it stays open.
- Place the hand model at the hand (it is a root entity: its own `Transform`).
- `HandPoseState` (engine-written) shows the weights, the `shape` and each finger's `curl`
  (1: closed all the way). Refused: code `anim.hand_pose`.
- Check with `anim_pose` on the finger bones: every bone stays outside the held collider.

## Reacting layers

`AnimReact { layers }` on any animated character. Each layer: `kind`, `bones` (share the turn,
root first), `param` (base name, P below), `amount`, `limit`, `time`, `axis`. Set the
parameters in `AnimParams` (script `setParam`, a graph, or `component_set`):

| kind | parameters | turn |
| --- | --- | --- |
| "Lean" | P_x, P_z: acceleration, m/s², world | toward it, `amount` degrees per m/s², at most `limit` |
| "Flinch" | P above 0 starts one (put back to 0), P_x, P_y, P_z: the point | away, `amount` degrees at strength 1, easing to 0 over `time` s |
| "Look" | P: weight 0 to 1; P_x, P_y, P_z: the point | last bone's `axis` toward it, at most `amount` degrees |
| "Breathe" | P: depth (empty `param`: always 1) | `amount` degrees about `axis` (bone's own), one breath per `time` s |

- Use a number parameter for a flinch, not a graph trigger (triggers clear before it reads).
- Layers run after overlays, before `AnimIk`, so a reach still lands. Refused: code
  `anim.react`.

## A shaped crowd body up close: touch it, hold a part (0839, 0840)

`BodyCharacter` beside `Model` and `Animator` draws a character as its `crowd` (the `CrowdDraw`
entity) draws copies: `shape`, `stance`, looks, and the parts of table body `body`. `AnimGait`
and `AnimIk` act on the shaped bones. To swap a copy, insert what
`engine_anim::body::character_of` returns, with `swap_layers`.

- `engine.bodyPick(e, from, way)` (`body_pick`): the part a ray meets; without `way`, the nearest.
- `engine.bodyEase(e, [{place, layer, lift, shift, mark}])` (`body_ease`): holds parts off the
  body, looks only; a call without one puts it back.
- `AnimGaitRelease`: a clip takes the body or a pair of legs, 0 to 1.
- Pegs and lost legs (0846): `AnimGaitLegs`; copies: `legs` of `body_set`.
