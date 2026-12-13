// Kit `cameras`: the test scene's player, so every camera has something to watch and the
// proofs replay. It runs a loop of points at a steady speed (placed by the script, so the
// motion is exactly even and the smoothness test measures the camera alone) and sends the cues in `self.state.runner.cues`:
// `{tick, to, kind, detail}` messages to the entity named `to` (shakes and cuts).
// A game replaces this with its own player; the camera only needs the player's tag.

interface Cue {
  tick: number;
  to: string;
  kind: string;
  detail: any;
}

export function start(self: Entity): void {
  const r = self.state.runner ?? {};
  self.state.runner = { speed: r.speed ?? 5, points: r.points ?? [], cues: r.cues ?? [], next: r.next ?? 0 };
}

export function update(self: Entity): void {
  const r = self.state.runner;
  const t = engine.tick;
  for (const c of r.cues as Cue[]) {
    const to = c.tick === t ? engine.find(c.to) : null;
    if (to) engine.send(to, c.kind, c.detail);
  }
  if (r.points.length === 0) return;
  const at = self.get("Transform")!.translation;
  let p = r.points[r.next];
  let dx = p[0] - at.x, dz = p[1] - at.z;
  if (dx * dx + dz * dz < 1e-6) {
    r.next = (r.next + 1) % r.points.length;
    p = r.points[r.next];
    dx = p[0] - at.x;
    dz = p[1] - at.z;
  }
  // One tick's step, never past the point (the next tick turns towards the one after).
  const l = Math.sqrt(dx * dx + dz * dz);
  const s = Math.min(l, r.speed * engine.dt);
  const half = Math.atan2(dx, dz) / 2;
  self.patch("Transform", {
    translation: { x: at.x + (dx / l) * s, y: at.y, z: at.z + (dz / l) * s },
    rotation: { x: 0, y: Math.sin(half), z: 0, w: Math.cos(half) },
  });
}
