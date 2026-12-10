# 0735: Objectives and quests kit

Date: 2026-12-10. Status: accepted (KIT-13). Focuses 1 (modularity), 2 (limited context),
3 (performance). The kits area had no spare number left (see 0731).

## Decision

- The kit `quests` is `quests.ts` (a module: `init`, `begin`, `progress`, `report`,
  `onMessage`, `lines`), `log.ts` (the whole script for the quest log entity, tagged `quests`),
  `tracker.ts` (a script for a `UiText`) and a ready `tracker.prefab.json`.
- A quest is plain data given in the log's `ScriptInit`: `id`, `title`, `ordered`, and steps
  `{key, text, need}`. It is copied into `self.state.quests` at `init`, with one record per
  started quest: `{done, n[]}`, the count of each step. Everything a save, a replay or a hash
  must see is there; the module keeps nothing of its own.
- Progress is one name, not a link between kits: anything that sees something calls
  `report(key, n)` or sends the message `quest` `{key, n}`. A report counts toward the first
  step with that `key` that is not done, in every started quest. In an ordered quest only the
  first step that is not done can count, so progress on a later step before its turn is
  ignored (and not stored): the order is a rule, not a hint. An unordered quest takes any step.
- Steps are counters (`need`, default 1) clamped at `need`. Events: `quest.started`,
  `quest.progress {id, step, n, need}`, `quest.step {id, step}`, `quest.done {id}`; each
  fires once per change, and a done quest is not started again.
- No clock is in the kit, so a pause or a slow world changes nothing in it.
- The tracker lists started quests, `[x]`/`[ ]` per step with `n/need`, an ordered quest
  showing its done steps and the next one; it writes the text only when it changes and finds
  the log by tag once, then by id (the pattern of the scoreboard HUD).

## Why not other ways

- Quest events as the input (`pickup.taken`, `board.goal`): scripts cannot subscribe to the
  event log, and a kit does not reach into another kit (area rules). A one-line `report` in
  the game's own script is the glue, and it works for every kit and every game rule.
- Quest definitions in a data file: a second place to load and save. `ScriptInit` is already
  scene data and the state copy is what a save keeps.

## Not done

Rewards (a game listens to `quest.done` and acts), branching quests, quest timers (use the
scoreboard timer) and a journal screen. A step whose key is reported before its quest is
started is not remembered.
