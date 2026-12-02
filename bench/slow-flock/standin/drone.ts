// A drone of the flock: it steers toward the middle of the whole flock and circles it.
// The middle is the same for every drone in a tick (drones change only their velocity, and
// positions move after all scripts ran), so the first drone of a tick computes it once.

const PULL = 0.4;
const SWIRL = 0.8;

let lastTick = -1;
let cx = 0;
let cy = 0;
let cz = 0;

function middle(): void {
  if (lastTick === engine.tick) return;
  lastTick = engine.tick;
  cx = 0;
  cy = 0;
  cz = 0;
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
}

export function update(self: Entity): void {
  const p = self.get("Position");
  const v = self.get("Velocity");
  if (!p || !v) return;
  middle();
  const dx = cx - p.x;
  const dz = cz - p.z;
  v.x = dx * PULL - dz * SWIRL;
  v.y = (cy - p.y) * PULL;
  v.z = dz * PULL + dx * SWIRL;
  self.set("Velocity", v);
}
