# Automatic playtests

`playtest_run` plays a game for you: seeds times players, with no autopilot written by
hand. It answers "can it be won, where do players die, where do they get stuck, is anything
out of reach" in one bounded answer (decision 0639). Starter games get
`tests/main.playtest.json` from `game_make`.

## The goal file

`tests/<name>.playtest.json`:

```json
{
  "scene": "scenes/main.scene.json", "seeds": [1, 2, 3], "ticks": 5400,
  "win": { "event": "won" },
  "lose": { "field": { "name": "game", "path": "ScriptState.data.result", "op": "eq", "value": "lost" } },
  "actions": [ { "action": "move_x", "values": [-1, 0, 1] }, { "action": "jump", "values": [0, 1] } ],
  "track": "player", "pickups": "pickup", "deaths": ["hurt"], "toward": "goal",
  "every": 6, "players": [ { "kind": "explorer" }, { "kind": "random" } ]
}
```

- `win` and `lose`: an `event` kind (a script's `engine.emit`), or a `field` of an entity by
  `entity` id or `name`, compared as in `test_run`.
- `actions`: what a player may set, and to which values (at most 64 combinations).
- `track`: the name of the entity whose position is where the player is. `cell` (default 1)
  is the size of a place in the report.
- `pickups`: the name of entities that count as reached once gone. `deaths`: event kinds
  recorded with the player's position. `toward`: an entity the explorer may head for.
- `every`: ticks between choices (default 8). `stall` (default 600) and `budget` (the
  explorer's simulated ticks per seed, default 8 x `ticks`) tune the search.

## Players

- `explorer`: keeps saved states of the places it has reached and returns to the ones tried
  least, then plays held random choices. Deaths end a branch, so lives never stop it. Its
  `ticks_to_win` is game time along the path that won.
- `random`: holds a seeded random choice each period, in one ordinary play.
- `script`: `{ "kind": "script", "path": "tests/bot.ts" }`. The bot runs on an extra
  entity, reads state with the normal script API and writes
  `self.state.press = { move_x: 1, jump: 0 }`; that becomes the next period's input.
- `input`: replays an input file, such as `tests/autoplay.inputs.json`.

## Reading the answer

Per player: `wins`, `win_rate`, `ticks_to_win`, `losses`, `timeouts`, `deaths` and `stalls`
(places with counts), `dead_ends` (places the player can enter but every way on was tried and
none leads back). `never_reached` lists pickups no run took, with positions. `heatmap` names
the PNG written when you pass `"heatmap": "tests/heat.png"` (visits; red deaths, cyan
pickups never reached). `cut_short` means `seconds` (default 120) stopped it; only then can
two calls differ.

An explorer that never wins on a level the autopilot wins usually needs a smaller `every`, a
larger `budget` or a `toward`. A random player that never wins is normal.
