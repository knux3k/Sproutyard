// The pause menu of the time-control example (decision 0340). Its entity has `WhilePaused`,
// so it keeps its turn while the game is paused, and its `engine.tick` and timers count every
// tick. The "pause" action (any player's, in co-op) pauses and resumes; the change takes hold
// from the next tick.
// Hooks and engine API: docs/ai/reference/marionette.d.ts.

function pressed(): boolean {
  if (engine.justPressed("pause")) return true;
  for (let p = 0; p < 4; p++) if (engine.justPressed("p" + p + ".pause")) return true;
  return false;
}

export function start(self: Entity): void {
  self.state.blinks = 0;
  engine.every(0.25, blink);
}

export function blink(self: Entity): void {
  self.state.blinks += 1;
}

export function update(self: Entity): void {
  if (!pressed()) return;
  const t = engine.resource("TimeControl");
  if (t === undefined) return;
  // `paused_ticks` is the engine's: pass it back as read.
  engine.setResource("TimeControl", { ...t, paused: !t.paused });
}
