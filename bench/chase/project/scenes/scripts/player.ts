// The player. When the level starts it puts itself and every enemy at a random spot of the
// yard (seeded, so a run repeats exactly). The player does not move.
// Hooks and engine API: sproutyard.d.ts (`sproutyard op script_types`).

const ENEMIES = ["enemy-1", "enemy-2", "enemy-3", "enemy-4"];

export function start(self: Entity): void {
  const p = self.get("Position")!;
  p.x = engine.rand() * 16 - 8;
  p.z = engine.rand() * 16 - 8;
  self.set("Position", p);
  for (const name of ENEMIES) {
    const e = engine.find(name)!;
    const q = e.get("Position")!;
    q.x = engine.rand() * 20 - 10;
    q.z = engine.rand() * 20 - 10;
    e.set("Position", q);
  }
}

export function update(self: Entity): void {}
