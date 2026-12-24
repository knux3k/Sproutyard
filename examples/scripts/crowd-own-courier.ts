// A courier the crowd's rows may follow (package NAV-8): it walks round a 40 m circle at
// 1 m/s for the first 21 seconds, then stands still so its followers can arrive.

export function update(self: Entity): void {
  const t = Math.min(engine.tick, 60 * 21);
  const a = (t * engine.dt) / 40;
  const tf = self.get("Transform")!;
  self.set("Transform", { ...tf, translation: { x: 40 * Math.sin(a), y: 0, z: 40 * Math.cos(a) } });
}
