// Moves one platform of examples/moving-platforms.scene.json by its name, from tick 60 on,
// and checks that the character standing on it ("<name>-rider") keeps its place on the
// platform within 1 cm: a `slipped` event says it did not (package PHY-1).
const START = 60;

interface Pose {
  x: number;
  y: number;
  z: number;
  yaw: number;
}

// Where the platform is at a tick: a pure function of the tick, so runs repeat exactly.
function poseAt(name: string, tick: number): Pose {
  const t = Math.max(0, tick - START) / 60;
  if (name === "lift") return { x: -20, y: 2 + 2 * (1 - Math.cos(t * 1.5)), z: 0, yaw: 0 };
  if (name === "ferry") return { x: -10, y: 2, z: 3 * Math.sin(t * 0.8), yaw: 0 };
  if (name === "turntable") return { x: 0, y: 2, z: 0, yaw: t * 1.2 };
  if (name === "carousel") {
    // Round a circle of 2 m, turning to face along it.
    const a = t * 0.6;
    return { x: 10 + 2 * Math.sin(a), y: 2, z: 2 - 2 * Math.cos(a), yaw: a };
  }
  // "stopper": 2 m/s for 2 s, stopped dead for 1 s, back for 2 s, stopped for 1 s.
  const p = t % 6;
  let z = 0;
  if (p < 2) z = 2 * p;
  else if (p < 3) z = 4;
  else if (p < 5) z = 4 - 2 * (p - 3);
  return { x: 20, y: 2, z: z, yaw: 0 };
}

export function update(self: Entity): void {
  const t = self.get("Transform");
  if (!t || self.name === null) return;
  const rider = engine.find(self.name + "-rider");
  const r = rider ? rider.get("Transform") : undefined;
  if (r) {
    // The rider in the platform's frame, as both stand after the last physics step.
    const yaw = 2 * Math.atan2(t.rotation.y, t.rotation.w);
    const dx = r.translation.x - t.translation.x;
    const dz = r.translation.z - t.translation.z;
    const c = Math.cos(-yaw);
    const s = Math.sin(-yaw);
    const rel = [c * dx + s * dz, r.translation.y - t.translation.y, -s * dx + c * dz];
    if (engine.tick === START) self.state.rel = rel;
    const was = self.state.rel;
    if (engine.tick > START && was) {
      const d = Math.hypot(rel[0] - was[0], rel[1] - was[1], rel[2] - was[2]);
      if (d > 0.01) engine.emit("slipped", { by: d });
    }
  }
  const p = poseAt(self.name, engine.tick);
  t.translation.x = p.x;
  t.translation.y = p.y;
  t.translation.z = p.z;
  t.rotation.x = 0;
  t.rotation.y = Math.sin(p.yaw / 2);
  t.rotation.z = 0;
  t.rotation.w = Math.cos(p.yaw / 2);
  self.set("Transform", t);
}
