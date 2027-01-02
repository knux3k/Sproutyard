// Gives every row of the crowd a body of its own (package ANI-16): legs from half to twice as
// long, and a stance from all fours to upright. Each row crosses the field to a place of its
// own, and every four seconds picks a pace: it stands, walks, trots or runs. No clip moves
// their feet: the bake lists the legs, and `CrowdGait` on the drawing entity steps them.
// Used by examples/crowd-walk.scene.json.

const CHANGE = 240;
const HALF = 29;
// Weapons and shields off, so that the legs show.
const HIDE = 0x7f;
const PACES = [0, 0.8, 1, 1.3, 1.8, 3];

// A whole number of 32 bits from `n`.
function hash(n: number): number {
  let h = Math.imul(n + 1, 0x9e3779b1) >>> 0;
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b) >>> 0;
  return (h ^ (h >>> 13)) >>> 0;
}

function place(n: number): Vec3 {
  const h = hash(n);
  const at = (v: number) => (v / 65535) * 2 * HALF - HALF;
  return { x: at(h & 0xffff), y: 0, z: at(h >>> 16) };
}

export function update(self: Entity): void {
  const t = engine.tick;
  if (engine.crowdCount(self) === 0) {
    const rows = self.get("Crowd")!.capacity;
    const at: Vec3[] = [];
    for (let r = 0; r < rows; r++) at.push(place(r));
    for (const r of engine.crowdAddMany(self, at, 0)) {
      const h = hash(r + 7919);
      engine.bodySet(r + 1, [h & 0xff], ((h >>> 8) & 0xff) / 255);
      engine.crowdBody(self, r, r + 1);
      const part = (bits: number) => ((h >>> bits) & 7) / 7;
      const second = { r: part(16), g: part(19), b: part(22), a: 1 };
      engine.crowdLook(self, r, { hide: HIDE, second });
    }
  }
  // A few rows a tick, so that no tick does the work of all.
  const rows = engine.crowdCount(self);
  for (let r = t % CHANGE; r < rows; r += CHANGE) {
    const k = hash(r * 31 + Math.floor(t / CHANGE) * 7907);
    engine.crowdPace(self, r, PACES[k % PACES.length]);
    engine.crowdSend(self, r, place(k));
  }
}
