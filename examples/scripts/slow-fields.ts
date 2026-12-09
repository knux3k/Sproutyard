// A slow system in a script (decision 0355): a field of 100,000 cells grows once every two
// seconds of game time, a slice of the cells each tick, instead of all at once. `passes`
// counts full passes, `seen` the cells of the current pass, so a test can check that each
// cell was visited exactly once per pass; `sum` mixes the cell numbers in visit order.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

const CELLS = 100000;

export function start(self: Entity): void {
  self.state.passes = 0;
  self.state.seen = 0;
  self.state.next = 0;
  self.state.sum = 0;
  engine.everySliced(2, CELLS, grow);
}

export function grow(self: Entity, from: number, to: number): void {
  const s = self.state;
  // Slices arrive in order and never overlap: each starts where the last one ended.
  if (from !== s.next) s.gaps = (s.gaps ?? 0) + 1;
  for (let c = from; c < to; c++) s.sum = (s.sum * 31 + c) % 1000003;
  s.seen += to - from;
  s.next = to;
  if (to === CELLS) {
    if (s.seen === CELLS) s.passes += 1;
    s.seen = 0;
    s.next = 0;
  }
}

export function update(self: Entity): void {}
