// Scatters every drone over a 40 m square when the level starts (seeded).

export function start(self: Entity): void {
  for (const d of engine.tagged("drone")) {
    const p = d.get("Position")!;
    p.x = engine.rand() * 40 - 20;
    p.y = engine.rand() * 6 + 2;
    p.z = engine.rand() * 40 - 20;
    d.set("Position", p);
  }
}

export function update(self: Entity): void {}
