---
name: marionette-write-script
description: Write or fix gameplay logic as a deterministic TypeScript script on an entity (hooks, engine API, timers, spawning, input). Use when adding behaviour, handling collisions or triggers, reading input, or debugging a script error or state hash.
---

# Write a game script

A script is an ES module next to the scene, attached with a `Script` component
(`component_set` with `{"path": "<name>.ts"}`, relative to the scene file). It runs once per
fixed tick. Run `marionette op script_types '{}'` once to write `marionette.d.ts`: read that
file for the exact API instead of guessing.

```ts
export function start(self: Entity): void {
  self.state.speed = 2;
}
export function update(self: Entity): void {
  const t = self.get("Transform");
  if (!t) return;
  t.translation.x += engine.action("move_x") * self.state.speed * engine.dt;
  self.set("Transform", t);
}
```

Optional hooks: `onCollisionEnter`, `onCollisionExit`, `onTriggerEnter`, `onTriggerExit`
(each `(self, other)`), `onDestroy`, `onEnable` / `onDisable`. A trigger is a `Collider`
with `sensor: true`. `e.setActive(false)` switches an entity and its children off (no turn,
body, sound or drawing; timers wait) after the script stage; `e.active` reads it.

## Shared code

Put code several scripts use in a helper file and import it with a relative path:
`import { clamp } from "../lib/math";` (`.ts` optional). Imports stay inside the project
(the folder with `marionette.json`); no packages, no `import()`. Each file loads once per
world, so a top-level `let` in a helper is shared by every script and is not saved: it is
reported as `script.module_state`. Refusals: `script.import_missing`,
`script.import_outside`, `script.import_bare`, `script.import_dynamic`. `script_reload`
lists the `changed` files and the scripts they `reached`.

## Rules

- State lives in `self.state` or components, never in module-level variables (not saved).
- `self.get(...)` returns a copy: change it, then `self.set(...)`, or change a few fields
  with `self.patch("Transform", { translation: { y: 2 } })`.
- Resources: `engine.resource(n)` reads, `engine.setResource(n, v)` writes (change scene
  with `SceneChange`, quit with `WindowControl`). Another entity's `state` is read-only.
- Time is `engine.dt` and `engine.tick`. No wall clock.
- Pause: set `paused` in the scene's `TimeControl` (keep the other fields); from the next
  tick only `WhilePaused` entities' scripts run. `scale: 0.5` is half speed.
- Random numbers come from `engine.rand()`. `Math.random` does not exist.
- Input is actions: `engine.action(name)`, `engine.pressed(name)`, `engine.justPressed(name)`.
- Timers: `engine.after(seconds, fn, arg)`, `engine.every(...)`, `engine.cancel(...)`; `fn` is
  an exported function of the same script. No generators or async.
- Other entities: `engine.find(name)`, `engine.entity(id)`, `engine.query("Collider")`,
  `engine.spawn(components, name, state)`, `engine.clone(template)`, `engine.destroy(entity)`,
  `engine.send(target, kind, detail)`. Queries: `engine.raycast`, `raycastAll`, `overlap`,
  `shapeCast`.
- Tags and children: `engine.tagged("enemy")` and `e.hasTag("enemy")` read the `Tags`
  component; `e.parent` and `e.children` follow `ChildOf`. `engine.destroy(e)` removes `e`'s
  children too, each after its own `onDestroy`.
- Sound: `engine.playSound(sound, {at, follow, volume, pitch, bus})` once, `engine.stopSound(e, fade)`
  (skill `marionette-synth-audio`).
- `sin`, `cos`, `pow` are the same on every machine; plain-object iteration order must never decide state.
- A loop over thousands of items every tick belongs in a job (skill `marionette-write-job`).

## Loop

1. Edit the file. In a live session `script_reload` swaps it in and keeps state.
2. Load errors come back as `script.*` diagnostics with line and column. Runtime throws are
   events of kind script error: read them with `observe_events`, logs with `observe_logs`.
3. Before `scene_run`, `script_check` finds misspelled component or resource names, unknown
   `engine` members, a missing `update` and syntax errors without running (`project_validate`
   runs it too). `types: true` adds `tsc` errors when `tsc` is installed.

## Checks

Run the scene twice with the same seed (`scene_run`): the hashes match. Add a scenario for
the behaviour (skill `marionette-test-game`).
