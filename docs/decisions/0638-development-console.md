# 0638: The development console is an engine module over recorded input

Date: 2026-12-13. Status: accepted. Roadmap package TLS-6. Focuses 1 (modularity), 2 (limited
context), 3 (performance) checked.

## Context

A person or an agent tuning a running game wants to pause it, slow it, change a value, move the
player and spawn a thing without leaving the window. The area rules say what a person types
enters as recorded input, so a recording replays, and a tool never changes the simulation
behind the game's back. Release packages must hold no console.

## Options

1. Run operations from the window against a session. The windowed player holds a `Sim`, not
   an agent session, and an operation's changes are not input: a recording would not replay.
2. A host-side text box outside the simulation. Its commands would not be recorded either.
3. A simulation module whose panel is a screen `UiPanel` with a `TextField` (INP-3, UI-3):
   typing is `text` and `edit` events, Enter is a `Submit` event, the commands are applied
   in `Stage::Input` to the same world on every run.

## Decision

Option 3, in the new crate `engine-console` behind the cargo feature `console`.

- Opening and closing are the recorded actions `console` and `console_close`. The window sets
  them from Backquote and Escape (the way it sets the `ui.screen.*` actions) when the module is
  in the build, so a replay sees the action and the scene's action map is never touched: a first
  version that added the actions to the map changed a pinned hash (`scene-with-input.v1`) and
  was dropped. The panel is an entity named `__console` that exists only while the console is
  open, so a scene that never opens it has the hash it had before (a test holds 30 ticks equal
  with and without the module). Output rows, kept in the unregistered resource `Console`, are
  rebuilt by a replay.
- Commands: `help`, `pause`, `resume`, `speed <scale>` (`TimeControl`), `res [Name]`,
  `set <Name> <json>` (a resource, checked like `resource_set`), `tp x y z` (the entity named
  `player`), `spawn <prefab> [x y z]` (`PrefabSet`), `layer [name|labels|off]`. A refused
  command prints an `error:` row and changes nothing.
- A game adds commands from a script with `engine.command(name, help)`: the name joins the
  unregistered `ConsoleCommands` list, the entity listens to the event `console_command`, and
  typing `name args` records that event with `{name, args}` for `onEvent` one tick later.
- `layer` writes names into the unregistered `ConsoleLayers`; the window adds them to a copy of
  each frame with `debug_draw::apply`, the code of `observe_screenshot`. The simulation never
  reads it, so the hash is equal with layers on.
- Release: the feature is in the default lists of `engine-agent` and `engine-cli` (development
  builds). A packaged game is built with `--no-default-features` and the features its files use
  (`detect_features`), which never names `console`, so its module list and binary have no
  console; a test checks the feature list. A variant that wants it (SHP-6) adds the feature.
- Not done here: the `op` command (running an operation against the live session). The
  windowed player has no agent session to run one in, and an operation that changes the
  world is not input a recording could replay. Left as the `op` part of the package.

## Consequences

Cost: one system in `Stage::Input` that returns at once while the console is closed (an
`ActionState` lookup and a resource read per tick). A peer in lockstep without the module would
diverge once the console is used, so a development console is for solo runs; netplay is
unchecked. One command runs per tick (a second Enter in the same tick is ignored).
