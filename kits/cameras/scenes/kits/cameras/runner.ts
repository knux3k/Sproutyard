// Kit `cameras`: the test scene's player, so every camera has something to watch and the
// proofs replay. It runs a loop of points at a steady speed (a kinematic character, moved by
// physics like a real player) and sends the cues in `self.state.runner.cues`:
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
  if (dx * dx + dz * dz < 0.25 * 0.25) {
    r.next = (r.next + 1) % r.points.length;
    p = r.points[r.next];
    dx = p[0] - at.x;
    dz = p[1] - at.z;
  }
  const l = Math.sqrt(dx * dx + dz * dz);
  const v = { x: (dx / l) * r.speed, y: 0, z: (dz / l) * r.speed };
  self.set("MoveIntent", { velocity: v, jump: false });
  const half = Math.atan2(v.x, v.z) / 2;
  self.patch("Transform", { rotation: { x: 0, y: Math.sin(half), z: 0, w: Math.cos(half) } });
}
