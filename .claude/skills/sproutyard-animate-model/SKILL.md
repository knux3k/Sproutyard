---
name: sproutyard-animate-model
description: Play, cross-fade and blend skeletal animation clips of a glTF model, from operations or a script. Use when a character or prop should move (idle, walk, run), blend clips, reach or look at a target, plant feet on uneven ground (IK), or find where a bone is.
---

# Animate a model

Clips come from the entity's `Model` (a glTF file with animations). The `Animator` component
holds the playing layers; it is saved with the scene and part of the state hash, so animation
is deterministic and replayable.

## Steps

1. List what the model has:
   `sproutyard op anim_clips '{"asset": "assets/hero.glb"}' --json` gives clip names, lengths,
   nodes, skins and morph targets. `#0` names the first clip when names are missing.
2. Play: `anim_play` with `id`, `clip`, and `scene` (written to the file) or `session` (live
   world only). Every other clip fades out over `fade` seconds (default 0.2). `speed` and
   `looping` are optional.
3. Blend: `anim_blend` sets one clip's weight without touching the others, for example walk
   0.7 and run 0.3 for a jog.
4. Stop: `anim_stop` fades out one clip, or all of them.
5. Check a bone: `anim_pose` returns world position and rotation of nodes after `ticks`
   (attach points).

## From a script

`self.playClip(clip, { fade, speed, looping })`, `self.blendClip(clip, weight, options)`,
`self.stopClip(clip)`. Drive blends from game state in `update` (run weight = speed over top).

## A character with states: an animation graph

When a character moves between states (idle, walk, run, jump, fall, land), write the logic
once as a graph file instead of in each script:

1. Write `<name>.animgraph.json` (`"format": "marionette.animgraph", "version": 1`): `params`
   (`number`, `bool`, `trigger`), `spaces` (a blend space whose `x` is a number param), and
   `layers`. A layer has `states` (`clip` is a clip or a space, `loop`, `speed`) and
   `transitions` (`from` a state or `*`, `to`, `when` conditions such as
   `{ "param": "speed", "op": ">", "value": 0.1 }` or `{ "param": "jump" }`, `exit` as a
   fraction of the clip, `fade` seconds). The first layer drives the `Animator`; another
   layer with a `mask` (e.g. `["chest"]`) is an upper-body overlay, and a state without
   `clip` fades it out.
2. `anim_graph_check` with `file` and `asset`: missing clips, unreachable states,
   transitions that never fire. Fix all of them.
3. Add `AnimGraph { file }` (relative to the scene) to the entity. The engine adds
   `AnimParams` and writes `AnimGraphState`.
4. Drive it from a script: `self.setParam("speed", v)`, `self.trigger("jump")`,
   `self.animState()`. From operations, `component_set` the whole `AnimParams` (every
   parameter: a missing one goes back to its default). Never `playClip` a graph entity.
5. Check: `anim_graph_state` at given `ticks`; `observe_events` with kind "anim_state" lists every
   transition with its tick, so a scenario can pin them.

A ready capsule character with a knight and this graph: kit `locomotion` (`kit_add`).

Transitions are tested in file order and at most one fires per layer per tick; a trigger
lasts one tick. Two states cannot share a clip on one layer.

## Reaching, looking, feet on the ground

A hand on a target, a head that follows something, feet on slopes and steps: `AnimIk`
chains, page `ik.md`. Stepping, no clip: `AnimGait`, `ik.md`. Fingers round held things,
lean, flinch: `hands-react.md`. Ragdolls, springy hair: `ragdoll.md`.

## Footsteps and root motion

Events at clip moments (`onAnimEvent`), walks that move the entity: `events.md`.

## Cutscenes and scripted sequences

Clips, path moves, camera cuts and blends, sounds, events and captions over time from a
`*.timeline.json` file played by `Timeline`, skippable, reviewed as a contact sheet
(`timeline_check`, `timeline_shots`): page `timeline.md`.

## Crowds

Thousands of copies drawn from a baked pose image (`anim_bake_crowd`, `CrowdDraw`):
`crowd.md`; stepping without clips: `crowd-walk.md`.

## Checks

- Take `observe_screenshot` at two different `ticks` values: the pose differs.
- A scenario with a state hash holds the animation steady (skill `sproutyard-test-game`).
- A humanoid with no clips gets them from the clip library (`retarget.md`). No skeleton:
  say so, do not fake it with transforms.
