# 0665: Models inside a running game: asks are events, answers are recorded input

Date: 2026-12-16. Status: accepted. Roadmap package AI-7. Focuses 1 (modularity), 2 (limited
context), 3 (performance).

## Context

A game may want a language model while it plays: a character that talks, a game master that
reacts. RULES.md rule 5 keeps that off unless a game opts in, the area rule says a model never
runs inside a tick, and a recording must replay without the model. Saves (decision 0370),
settings (0611) and rebinding (0510) already solve the shape: the request is simulation, a
host acts between ticks, the answer comes back as recorded input.

## Decision

1. **Opting in** is the scene resource `AskConfig { file }`, naming a `*.ask.json` file next to
   the scene (format `sproutyard.ask`, version 1): the system text, the answer's fields, the
   budget, the scripted fallback answers, the on-screen notice for player text and the
   ticks a fallback or offline answer waits. The module `ask` (crate `engine-ask`, cargo
   feature `ask`) reads it when the world is built and refuses to start, with
   `ask.no_budget`, when the file sets no budget or a zero one.
2. **Asking** is the event `ask` with `{ id, text, player }` (scripts: `engine.emit("ask",
   ...)`): no new resource, no new script call. `id` is the game's own (any JSON value), echoed
   in the answer.
3. **The host** (`engine_ask::AskHost`: `scene_run` with `ask`, the window) reads the ask events
   after each tick and answers each one with the game's language provider (`providers.json`,
   mock by default) or with a fallback. The fallback is used when the run has no provider
   (`ask: "fallback"`, every test), the budget is spent (requests per minute of game time,
   tokens per answer, tokens and US dollars per session), the provider is not ready (no key,
   no network), the call fails, the answer does not fit the declared fields, or the ask
   carries player text while no `UiText` on screen shows the game's notice. A fallback is
   the first entry whose `when` is in the ask's text, else the entries without `when` in
   turn by ask count.
4. **The answer is recorded input**: a new kind of input event, `answer` (a JSON text: `id`,
   `entity`, `from` `model` or `fallback`, `why` for a fallback, `data`). The input stage puts
   the tick's answers in the unregistered resource `engine_input::Answers` and records them as
   it records typed text (decision 0513). The `ask` module checks each against the declared
   fields again (a hand-edited recording is input too) and logs the event `ask_answer`
   (entity: the asker), or `ask_refused` with a code. Scripts hear it with
   `engine.listen("ask_answer")`.
5. **Answers are data**: fields are `text` (up to N bytes), `choice` (one of a list), `int`
   (a range) and `flag`. The provider gets the fields as a JSON Schema in the new optional
   `TextRequest::answer`; the mock answers that schema with a deterministic object, so
   examples and tests get valid model-shaped answers without a network.

## Why

- Events and recorded input reuse two paths every module already uses; the simulation
  never waits for the model, and a recording replays with the provider removed.
- The fallback makes every failure a normal game path, so a game cannot hang on a network.
- A schema checked twice (host and simulation) means nothing a model writes enters the game
  unless it fits what the game declared.

## Not chosen

- A registered `Asks` resource scripts write: a second way to do what events already do.
- Calling the provider on a worker thread in this slice: the mock answers at once, and live
  calls are owner sessions. A window waits for a live answer between ticks; a worker is the
  first follow-up when live use starts.
