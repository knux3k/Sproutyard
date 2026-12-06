# 0452: How an animation graph steps: order, ties, triggers, exit times

Date: 2026-12-06. Status: accepted. Package ANI-2.

## Context

A graph (decision 0451) must give the same states on every machine, after a save and
restore, and in a replay. Engines differ on the details that decide that: Unity keeps a
trigger set until a transition uses it and can test several transitions per frame;
Godot and Unreal let a transition interrupt another under per-transition settings. Each
choice either removes or creates a class of bugs, so it is written down here once.

## Decision

The step runs in `Stage::Effects`, chained right before the pose is sampled, so a parameter
a script sets in a tick acts in the same tick. For every entity with a graph:

1. Each graph blend space moves toward the parameters it reads (at its `rate`).
2. Layers in file order. A layer with no current state enters its `start` state with no
   fade (a new entity, a layer added to the file). Otherwise its transitions are tested in
   file order and the first that holds fires; nothing else is tested on that layer this
   tick, so a layer changes state at most once per tick. A transition holds when `from` is
   the current state, or `*` and its `to` is not the current state; every condition holds;
   and, with `exit`, the current clip's normalized time (layer time over clip length; a
   synced space's phase) has reached it.
3. A transition may fire during an earlier fade: the new fade starts from the weights as
   they are (the `Animator`'s cross-fade). There is no per-transition interruption setting.
4. Entering a state restarts its clip (from its end when `speed` is negative), also when it
   was still fading out.
5. Triggers go back to 0 after every layer has been tested, used or not. A trigger means
   "this tick"; one that no transition wanted cannot fire a surprise transition later.
6. Seconds in the state grow by the step, and a finished fade clears `from`.
7. Each transition taken logs one `anim_state` event (`layer`, `from`, `to`) in scene-id
   order, so scenario tests pin transitions by tick.

Entities are independent, so query order does not change results. An entity that is off
holds its graph like its clips (decision 0342). Two states of one layer cannot share a
clip: the `Animator` keys layers by clip name, so a fade between them would have nothing to
fade. `anim_graph_check` and the unit tests cover the cases above.

## Alternatives

- Triggers kept until used (Unity): a jump pressed mid-air fires on landing. Some games
  want that buffering; they keep it in their own script and trigger again.
- Several transitions per tick until the state settles: order then depends on chains, and
  an any-state loop can spin. One per tick is simple to read in a state table.

## Focuses

Performance: per character a tick costs a few condition tests and, on a transition, one
`play` call; no allocation unless a state changes or the file changes. Context and tokens:
the rules fit in the skill's few lines and a state per tick is one small answer.
