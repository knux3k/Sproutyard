// Kit `scoreboard`: for the test scene only, on an entity with `WhilePaused`. Pauses the game
// at tick 60 and resumes it at tick 90 (its own tick counter runs while paused), to show the
// timer does not count a pause.
export function update(_self: Entity): void {
  const t = engine.tick;
  if (t !== 60 && t !== 90) return;
  const c = engine.resource("TimeControl");
  engine.setResource("TimeControl", { ...c, paused: t === 60 });
}
