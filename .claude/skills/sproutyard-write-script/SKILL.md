---
name: sproutyard-write-script
description: Write or fix gameplay logic as a deterministic TypeScript script on an entity (hooks, engine API, timers, spawning, input). Use when adding behaviour, handling collisions or triggers, reading input, or debugging a script error or state hash.
---

# Write a game script

A script is an ES module next to the scene, attached with a `Script` component
(`component_set` with `{"path": "<name>.ts"}`, relative to the scene file). It runs once per
fixed tick. Run `sproutyard op script_types '{}'` once to write `sproutyard.d.ts`: read that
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

## Pages

Imports: `shared-code.md`. Curves: `tweens.md`. Noise: `noise.md`. Slices: `slow-systems.md`.

## Rules

- State lives in `self.state` or components, never in module-level variables (not saved).
- `self.get(...)` returns a copy: change it, then `self.set(...)`, or change a few fields
  with `self.patch("Transform", { translation: { y: 2 } })`.
- Resources: `engine.resource(n)` reads, `engine.setResource(n, v)` writes (quit with
  `WindowControl`). Another entity's `state` is read-only.
- Scenes: `SceneChange` replaces the scene (a window shows its `LoadingCard` meanwhile);
  `engine.game.set(key, v)` / `get(key)` outlive it. `engine.addScene(path, tag)` / `engine.removeScene(tag)`: a shared HUD.
- Time: `engine.dt`, `engine.tick`. No wall clock.
- Pause: set `paused` in the scene's `TimeControl` (keep the other fields); from the next
  tick only `WhilePaused` entities' scripts run. `scale: 0.5` is half speed.
- Random numbers: `engine.rand()` (no `Math.random`).
- Input: `engine.action(name)`, `engine.pressed(name)`, `engine.justPressed(name)`.
- Pointer (recorded, 0 to 1 from the top-left): `engine.pointer` (`x`, `y`, `inside`, `hover`).
  Click the world: `const r = engine.screenRay(p.x, p.y)` then `engine.raycast(r.origin,
  r.direction)`; `engine.worldToScreen(pos)` places a marker. Never pixels.
- Timers: `engine.after(seconds, fn, arg)`, `engine.every(...)`, `engine.cancel(...)`; `fn` is
  an exported function of the same script. No generators or async.
- Other entities: `engine.find(name)`, `engine.entity(id)`, `engine.query("Collider")`,
  `engine.spawn(components, name, state)`, `engine.clone(template)`, `engine.destroy(entity)`,
  `engine.send(target, kind, detail)`. Queries: `engine.raycast`, `raycastAll`, `overlap`,
  `shapeCast`.
- Tags and children: `engine.tagged("enemy")` and `e.hasTag("enemy")` read the `Tags`
  component; `e.parent` and `e.children` follow `ChildOf`. `engine.destroy(e)` removes `e`'s
  children too, each after its own `onDestroy`.
- Sound: `engine.playSound(sound, {at, follow, volume, pitch, bus})`, `engine.stopSound(e, fade)`
  (skill `sproutyard-synth-audio`). Saves: `engine.save(slot)`, `engine.load(slot)`,
  `engine.saveSlot(slot)` (skill `sproutyard-save-games`).
- `sin`, `cos`, `pow` are the same everywhere; plain-object key order must never decide state.
- A loop over thousands of items every tick belongs in a job (skill `sproutyard-write-job`).

## Loop

1. Edit the file. In a live session `script_reload` swaps it in and keeps state.
2. Load errors come back as `script.*` diagnostics with line and column. Runtime throws are
   events of kind script error: read them with `observe_events`, logs with `observe_logs`.
3. Before `scene_run`, `script_check` finds misspelled component or resource names, unknown
   `engine` members, a missing `update` and syntax errors without running. `types: true`
   adds `tsc` errors when `tsc` is installed.

## Checks

Run the scene twice with the same seed (`scene_run`): the hashes match. Add a scenario
(skill `sproutyard-test-game`).
