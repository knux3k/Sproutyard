// Drops crates from the sky: one every EVERY seconds at a random spot along the line, MAX in
// all, then stops its timer. Crates fall and rest on the ground (y = 0).

const MAX = 10;
const EVERY = 0.5;

export function start(self: Entity): void {
  self.state.made = 0;
  engine.every(EVERY, drop);
}

export function drop(self: Entity): void {
  if (self.state.made >= MAX) {
    engine.cancel(drop);
    return;
  }
  const x = engine.rand() * 10 - 5;
  engine.spawn(
    {
      Position: { x, y: 8, z: 0 },
      Velocity: { x: 0, y: 0, z: 0 },
      Tags: { tags: ["crate"] },
      Script: { path: "scripts/crate.ts" },
    },
    `crate-${self.state.made}`,
  );
  self.state.made += 1;
}

export function update(self: Entity): void {}
