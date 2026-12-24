# 0774: Memory stays flat however long a game runs

Status: accepted. Amends 0181 (game shaders), 0401 (entity surfaces) and 0032 (memory rules).

## Problem

- A game shader's material is cached under a key that holds the bits of its parameters. A
  parameter that moves (a glow, a health bar, a dissolve) made a buffer and a bind group every
  frame, and nothing let go of them: 600 frames of one object left 589 of each.
- The textures of entity surfaces were emptied whole when more than 256 were loaded. A scene
  whose single frame needs more read all its files from disk and uploaded them again every
  frame.
- Every action change was recorded for as long as the game ran, and the recording was part of
  every save. Axes, the cursor and headset poses change every tick, so memory and save files
  grew for the whole session, in games where nobody can ask for the recording.

## Decision

- Both material caches note the frame that last drew each entry. Past a limit (128 materials,
  256 textures, 1,024 bind groups) entries unused for 16 frames go. The next eviction waits
  until there are twice as many as the last one left, so a scene that needs more than the limit
  keeps everything it draws and is not searched every frame. 16 frames, not 1: the eyes and
  camera images of one picture are prepared one after another.
- `Renderer::trim`, called at a scene change, empties the materials of game shaders as it does
  those of surfaces.
- `engine_input::keep_recording(world, keep)`. Worlds start with the recording on, so agent
  sessions, tests and replays are as before. A window or headset run records only with
  `--record`, a web page only after `Game.record()`, a network match never (it has its own
  frame recorder). The host says so every frame, since a loaded save brings its own recording.

## Alternatives

- One buffer with dynamic offsets for all parameters: also saves the bind group per change, but
  changes the layout every game shader is built against. Possible later without changing games.
- Keeping the last N recorded events: a recording without its start cannot be replayed.
- Leaving the recording out of saves only: memory would still grow, and an agent session that
  loads its own save would lose the inputs before it.

## Consequences

- A player's save from an earlier version loses the recording in it when it is loaded.
- Results do not change: the recording was never part of the state hash.
- Proof: `material_memory.rs` in engine-render, `a_host_can_keep_no_recording` in engine-input.
