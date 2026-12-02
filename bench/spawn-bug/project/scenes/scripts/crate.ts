// A falling crate: gravity until it reaches the ground, then it rests there.

const GRAVITY = 9.8;

export function update(self: Entity): void {
  const p = self.get("Position");
  const v = self.get("Velocity");
  if (!p || !v) return;
  if (p.y <= 0) {
    p.y = 0;
    v.y = 0;
    self.set("Position", p);
  } else {
    v.y -= GRAVITY * engine.dt;
  }
  self.set("Velocity", v);
}
