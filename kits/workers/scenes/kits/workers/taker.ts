// Kit `workers`, test stand-in: takes crowd row 0 out as an entity at tick 300, puts it back
// at tick 600, and says `workers.kept` when its job, load and needs are what they were.
// Set the board's id in `self.state.board`.
function mine(self: Entity): string {
  const w = engine.entity(self.state.board ?? 1000)?.state.workers;
  return JSON.stringify([w.job[0], w.ph[0], w.load[0], w.nt[0], w.nd.rest[0]]);
}

export function update(self: Entity): void {
  const t = engine.tick;
  const board = self.state.board ?? 1000;
  if (t === 300) {
    self.state.out = engine.crowdTake(board, 0).id;
    self.state.before = mine(self);
  } else if (t === 600) {
    engine.crowdPut(self.state.out);
    // Nothing of the worker moved while it was out: the board skips rows that are out.
    engine.emit(mine(self) === self.state.before ? "workers.kept" : "workers.lost", {});
  }
}
