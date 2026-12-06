# 0451: Animation graphs are files that drive the Animator

Date: 2026-12-06. Status: accepted. Package ANI-2.

## Context

A script had to say which clip plays, when to fade and when a jump ends, and every
character repeated that logic. Other engines solve it with a state machine over named
parameters (Unity's Animator Controller, Unreal's Animation Blueprint state machines,
Godot's AnimationTree). The porting table listed animator parameters and state machines as
gaps.

## Decision

- A graph is a file `*.animgraph.json` (`format: "marionette.animgraph"`, version 1), named
  by the component `AnimGraph { file }` (relative to the scene, like a `Model` asset). It
  holds parameters (`number`, `bool`, `trigger`), blend spaces whose `x` and `y` are
  parameters, and layers. A layer has states (a clip or a space, `speed`, `loop`) and
  transitions (`from` a state or `*` for any state, `to`, conditions on parameters, an
  optional `exit` time, a `fade`). The first layer drives the `Animator`; every other layer
  drives the `AnimOverlays` overlay of its name, with its `mask`, `additive` and `weight`.
  A state of such a layer may name no clip, which fades the overlay out.
- Two more components sit beside it: `AnimParams { values }` (name and number per
  parameter; bools and triggers are 0 or 1) and the engine-written `AnimGraphState`
  (per layer: state, the state it is fading from, seconds in the state, fade). All three
  are scene data: hashed, saved and restored like the `Animator` they drive.
- The graph does not replace the `Animator`, `BlendSpaces` or `AnimOverlays`: it calls the
  same `play`, `stop` and `set_param` code an operation or a script would, so the pose code
  is unchanged and a model without `AnimGraph` animates as before.
- Files are read in `Module::init`, a live edit and an asset reload, never during a tick.
  They are checked at load: a malformed file is refused with `anim.graph_file` or
  `anim.graph` (the file and the path inside it named), a state whose clip the model lacks
  with `anim.graph_clip` (file, layer, state and entity named). `anim_graph_check` also
  finds what loads but is probably wrong: states nothing reaches, transitions that can
  never fire. `project_validate` checks every graph file of a project.
- Scripts: `entity.setParam(name, value)`, `entity.trigger(name)`, `entity.animState()`.
  Operations: `anim_graph_check`, `anim_graph_state`. An agent sets parameters by editing
  `AnimParams` like any component (`component_set`, which the load checks refuse for an
  unknown name); a separate `anim_param` operation was built and dropped, because the full
  tool listing had about 1 KB left under its pinned size (decision 0657).

## Alternatives

- The graph inside the scene as a component: refused by the roadmap rule that larger
  structures are their own files; one graph is shared by every character that uses it.
- A graph that samples clips itself: two pose paths to keep identical. Driving the
  `Animator` keeps one.

## Focuses

Modularity: a new optional component set in the existing crate, no new crate. Context and
tokens: a locomotion graph is about 1.5 KB of JSON and replaces per-character script logic;
`anim_graph_state` answers in a few hundred bytes. Performance: names resolve to indices at
load, a tick tests a handful of conditions per character. Graphics: unchanged.
