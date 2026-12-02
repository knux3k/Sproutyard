// A drone of the flock: it steers toward the middle of the whole flock and circles it.

const PULL = 0.4;
const SWIRL = 0.8;

export function update(self: Entity): void {
  const p = self.get("Position");
  const v = self.get("Velocity");
  if (!p || !v) return;
  // The middle of the flock.
  let cx = 0;
  let cy = 0;
  let cz = 0;
  const all = engine.tagged("drone");
  for (const d of all) {
    const q = d.get("Position")!;
    cx += q.x;
    cy += q.y;
    cz += q.z;
  }
  cx /= all.length;
  cy /= all.length;
  cz /= all.length;
  const dx = cx - p.x;
  const dz = cz - p.z;
  v.x = dx * PULL - dz * SWIRL;
  v.y = (cy - p.y) * PULL;
  v.z = dz * PULL + dx * SWIRL;
  self.set("Velocity", v);
}
