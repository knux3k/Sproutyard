// Gameplay side of the time-control example (decision 0340). Its clock is game time: while
// the game is paused it gets no turn, and `engine.tick` and its timers stand still, so the
// one-second bell rings one second of play after the start, however long a pause lasts.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

export function start(self: Entity): void {
  self.state.rang = -1;
  self.state.chimes = 0;
  engine.after(1, bell);
  engine.every(0.25, chime);
}

export function bell(self: Entity): void {
  self.state.rang = engine.tick;
}

export function chime(self: Entity): void {
  self.state.chimes += 1;
}

export function update(self: Entity): void {}
