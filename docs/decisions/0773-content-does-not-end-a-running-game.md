# 0773: Broken content does not end or hang a running game

Status: accepted. Amends 0005 (diagnostics), 0032 (script limits), 0509 (streamed sound) and
0581 (scatter as state).

## Problem

The critical read of the engine found ordinary content that ended or froze a game:

- Any diagnostic from the renderer closed the window, warnings too: a missing sprite spawned in
  the middle of a level, a crowd whose image cards do not fit, a shader broken while watched.
- An image with a side over 8,192 pixels ended the process inside the graphics library.
- A looping sound with no samples hung the game; a streamed MP3 shorter than its header says
  never ended and kept a processor core busy.
- A script that destroyed the scene's only camera closed the game.
- A script loop around `engine.spawn` filled the machine's memory, and an endless `await` loop
  ran for over a minute: the work budget saw one step per engine call or promise job. A getter
  that calls the engine, inside a value given to the engine, waited for itself for ever.
- `crowdPut` and `scatterPut` remove an entity at once. When its script had a turn in that tick,
  writing the turn's result panicked outside the guard around scripts.
- A scatter smaller than one grid step divided by zero when its ground changed.
- A timeline's looping clip counted every length since its start as a wrap of the current tick:
  its marks fired up to four times a tick and root motion ran away.

## Decision

- `engine_render::Problems` decides for every host loop. Before the first drawn frame an error
  ends the run, so an author sees a wrong path at once. Afterwards each problem is told once (at
  most 64 in a run) through `WindowHooks::problem` / `XrHooks::problem`, which put it into the
  run's report and the player's log, and the frame is drawn without the broken part. A lost
  camera leaves the view where it last was. An environment image that cannot be read is read
  once, and the scene goes without one until another is asked for or the file changes.
- `MAX_TEXTURE_SIDE` is 8,192, the limit the GPU device is opened with. A larger image is an error
  naming the file and the import setting that shrinks it. In a model it is halved until it
  fits, with a note, since a model's images have no import setting of their own.
- Sounds with no samples or no sample rate are refused when loaded. A streamed file's packets are
  counted once at load and playing ends there. A file whose time does not start at 0 is decoded
  whole instead, because the streaming decoder never finds its first frame.
- Engine calls (1/64 of an interrupt check), entities made (1/4), questions to physics or rows
  (1/4), routes (4), scans of all entities, text given to the engine and promise jobs (4) are
  charged to the script's work budget. The numbers allow 3.2 million calls or 200,000 entities
  in one hook of one entity. The promise jobs of a hook have a budget of their own.
- Scripts cannot take a world past `MAX_ENTITIES`, 500,000: `script.too_many_entities`. The
  budget bounds one call, not a loop that runs again every tick.
- QuickJS cannot drop queued jobs, and stopping one leaves the rest. When promise jobs run past
  the budget, the script engine of that world starts again after the stage from the modules it
  holds. Module state is lost, as after a load; entity state and timers are not. `async` in
  scripts stays unsupported; this only keeps it from hanging the game.
- An engine call made by a getter while the engine reads the value throws; `set` then reads the
  value as JSON text, outside the call, so such a getter works there.
- Results of a turn whose entity is gone are dropped, and an entity put back before its turn gets
  none. What was under it goes with it.
- A window the system takes away takes its size and hidden state with it. A size of 0 left over
  from it could keep a phone game asleep after coming back.

## Alternatives

- Opening the device with the GPU's own, larger texture limit: the same game would then fail on
  another machine.
- Running the left-over jobs with no memory to allocate, so that none can queue another: QuickJS
  ends the process when settling a promise fails to allocate.
- Turning a script off after an overrun: one bad tick would take a character out of the game.
- A time limit for scripts: the cut-off point would differ between machines and break replays.

## Consequences

- A game can now run with something missing on screen. The log and the run's `problems` say what.
- A hook that makes more than 200,000 entities in one call is stopped; spread them over ticks.
- Proof: `oversized.rs` and the `problems` tests in engine-render, `misbehaving.rs` in
  engine-script, the `clip` tests in engine-audio, `scatter.rs`, and
  `a_looping_clip_far_into_its_play_wraps_once_per_length` in engine-anim.
