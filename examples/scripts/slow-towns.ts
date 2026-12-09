// A second slow system that shares the tick budget with the fields (decision 0356): 3,000
// towns trade once a second. With `SlowSystems.budget_units` below both slices together, the
// two take turns and each waits now and then; nothing is skipped.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

export function start(self: Entity): void {
  self.state.trades = 0;
  self.state.towns = 3000;
  engine.everySliced(1, self.state.towns, trade);
}

export function trade(self: Entity, from: number, to: number): void {
  self.state.trades += to - from;
  // Every 6,000 trades a town is founded: a new count joins the running pass.
  if (self.state.trades % 6000 < to - from) {
    self.state.towns += 1;
    engine.everySliced(1, self.state.towns, trade);
  }
}

export function update(self: Entity): void {}
