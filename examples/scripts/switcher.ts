// Switches entities off and back on (decision 0342): every 0.2 s one of four crates, and
// every 0.5 s the "rack" parent with everything under it. A switched-off entity keeps its
// components but has no body, drawing, sound or script turn until it is on again.
// Hooks and engine API: docs/ai/reference/marionette.d.ts.

const CRATES = ["crate-1", "crate-2", "crate-3", "crate-4"];

export function start(self: Entity): void {
  self.state.next = 0;
  engine.every(0.2, crate);
  engine.every(0.5, rack);
}

export function crate(self: Entity): void {
  const c = engine.find(CRATES[self.state.next % CRATES.length])!;
  c.setActive(!c.active);
  self.state.next += 1;
}

export function rack(self: Entity): void {
  const r = engine.find("rack")!;
  r.setActive(!r.active);
}

export function update(self: Entity): void {}
