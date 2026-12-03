# 0716: One-off work can end in the background while frames are drawn

Status: accepted

## Context

A game sometimes meets something new in play and must make it before it can draw it: a mesh
grown from a seeded shape, a texture baked, a file decoded. The work takes tens of
milliseconds once. Done inside the tick it is a visible hitch; the job pool only shortens it,
because `map_chunks` and the like return when the work is done. Nothing in the engine let a
tick hand work over and take the result on a later tick.

## Choice

- `Jobs::later(work) -> Later<T>` runs a `FnOnce() -> T + Send + 'static` on the job pool and
  returns at once. `Later::take` gives the result on the first call after it is there (never
  waits), `Later::wait` waits, `Later::is_done` asks. A panic in `work` comes back on the
  thread that takes or waits.
- The work goes to the background only while `marionette_jobs::background_work()` is on. The
  CLI's windowed run and headset run turn it on for their length, with background writes
  (decision 0708), through one helper. Everywhere else, and on an inline pool, `later` runs the
  work inside the call: headless runs, tests and pictures get the result at once and stay the
  same every time.
- Results arrive at machine-dependent times, so they must stay out of the state hash (meshes,
  caches) or be waited for at a tick the data chooses. The jobs crate's determinism rules
  name this exception.

## Consequences

A game keeps the `Later` next to what it is for and draws the thing once its result is there,
or draws a stand-in until then. The headset run now also writes in the background, as the
windowed run already did.
