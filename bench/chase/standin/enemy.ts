// An enemy: walks straight at the player at SPEED meters per second and stops on reaching
// them.

const SPEED = 3;

export function update(self: Entity): void {
  const p = self.get("Position");
  const v = self.get("Velocity");
  const t = engine.find("player")?.get("Position");
  if (!p || !v || !t) return;
  const dx = t.x - p.x;
  const dz = t.z - p.z;
  const d = Math.sqrt(dx * dx + dz * dz);
  // The last step lands on the player instead of passing it.
  const step = Math.min(SPEED, d / engine.dt);
  v.x = d > 1e-6 ? (dx / d) * step : 0;
  v.z = d > 1e-6 ? (dz / d) * step : 0;
  self.set("Velocity", v);
}
