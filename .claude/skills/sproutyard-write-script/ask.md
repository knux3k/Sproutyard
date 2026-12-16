# Ask a language model while the game plays

Off unless the scene opts in (decision 0665). A model never runs inside a tick: a script
emits an `ask` event, a host answers between ticks, and the answer comes back as recorded
input some ticks later, so a recording replays with no model at all.

1. Put `AskConfig { file: "keeper.ask.json" }` in the scene's resources. The file, next to
   the scene:

```json
{ "format": "sproutyard.ask", "version": 1,
  "system": "You are the ferry keeper. Answer in one short sentence.",
  "answer": { "say": { "text": 160 }, "mood": { "choice": ["calm", "wary"] },
              "trust": { "int": [-1, 1] }, "leave": "flag" },
  "budget": { "per_minute": 6, "tokens_per_answer": 200, "tokens": 20000, "usd": 0.05 },
  "fallback": [ { "when": "fare", "answer": { "say": "One coin.", "mood": "calm", "trust": 0, "leave": false } },
                { "answer": { "say": "Hm.", "mood": "wary", "trust": 0, "leave": false } } ],
  "wait_ticks": 20 }
```

   No budget, or a zero one, and the scene does not start (`ask.no_budget`). Every fallback
   has exactly the declared fields, and one has no `when`.
2. Ask and hear the answer:

```ts
export function start(self: Entity) { engine.listen("ask_answer"); engine.listen("ask_refused"); }
export function update(self: Entity) {
  if (engine.tick === 60) engine.emit("ask", { id: 1, text: "What is the fare?" });
}
export function onEvent(self: Entity, e: EngineEvent) {
  if (e.kind === "ask_answer" && e.entity === self.id) self.state.mood = e.detail.data.mood;
}
```

   `detail` is `{ id, from, why, data }`: `from` is `model` or `fallback`; `why` says why
   a fallback answered (`no_provider`, `budget`, `offline`, `failed`, `invalid`,
   `player_text`, `too_long`). `ask_refused` (`ask.bad_answer`) means an answer did not fit.
3. Text a player typed goes in with `player: true`. It reaches a provider only while a
   `UiText` on screen shows the file's `notice`; otherwise a fallback answers.

## Run and check

- `scene_run` with `ask: "fallback"`: scripted answers only (tests, CI). `ask: "provider"`:
  the project's language provider (`providers.json`; the free mock unless a person chose
  another, which costs them money). No `ask`: nothing answers, as a replay needs.
- `sproutyard run <scene> --headless --ask provider --record r.inputs.json`, then
  `--input r.inputs.json` without `--ask`: the same hash. A window answers by itself.
- The run's `ask` output counts model answers, fallbacks by reason, tokens and dollars.
