# 0730: Make things from prompts in the headset (`xr --create`), and live worlds follow their scene file

Status: accepted

## Problem

A headset run loaded its scene once. Making something with the AI meant taking the headset
off, typing in Sproutyard Studio and starting again. The owner tests with controllers only
(no keyboard), so an in-headset path had to be pick-only.

## Decision

- `engine_core::live_edit::follow(sim, old, new)`: brings a running world from one version
  of its scene to the next. Every entity and resource that differs goes in through
  `LiveWorld` (decision 0350), so what the change did not touch keeps its runtime state (the
  player where they walked to, a body in flight). If any change cannot go in place, the world
  is reloaded from the new scene (tick, RNG, event log kept). The new scene is validated first,
  so one that does not load leaves the world as it was.
- `sproutyard xr <scene> --create [--prompts list.json]`: a panel of up to 8 preset prompts
  (built-in list when none is given), an undo and, while the agent works, a stop button. It
  follows the play space (`UiAnchor` on the rig) and turns to the player. Each controller gets
  a laser (`UiRay` on an aim entity, decision 0729) pressed by its trigger. The panel and
  lasers are scene entities made through `LiveWorld` with ids from 2^40 up; they are never
  written to the scene file.
- A picked prompt, with where the player's head is and which way it faces, goes to the
  same coding agent bridge as Sproutyard Studio (decision 0131: Claude Code by default with
  the engine's MCP server, or `SPROUTYARD_STUDIO_AI`). The agent edits the scene file through
  operations; the run looks at the file every 250 ms and follows it. Undo writes back the
  text from before the last prompt (16 kept). The engine still never calls a model API itself.
- `--create-pick N` picks prompt N at tick 30, for checks without a person. The report gets
  a `create` object (turns, in place, reloads, undos, status, problems).
- Studio's system note no longer says "from Sproutyard Studio", since both use it.

## Consequences

- Only the agent's file edits reach the world: a change the agent makes to a live session
  (`session_*`) would not. It edits files, as Studio's note tells it.
- The panel and lasers are part of the world's state hash in a create run.
- Unchecked: never worn; the Monado simulated headset runs the whole path with a stand-in
  agent (`engine-cli` test `create_mode_follows_the_agent_on_an_openxr_runtime`). A real
  agent turn costs the owner's Claude Code plan, not API credits.
