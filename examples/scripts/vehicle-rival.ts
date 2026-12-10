// Vehicle race (PHY-3, decision 0473): the rival car is a `Vehicle` driven through
// `VehicleInput` by this script, an AI driver. It aims at a point a few metres ahead on the
// inner line, lifts and brakes for the curves, and counts laps the way the player's car does.

const PACE = 15; // m/s on the straights
const CURVE = 8.5; // m/s through the curves
const LANE = 10.5; // radius of its line around the curves (and z of the straights)
const HALF = 20; // the straights run from x = -20 to 20
const AHEAD = 6; // metres it looks ahead
const LAPS = 3;

// The point `ahead` metres further along the line from the one nearest to (x, z). The track
// runs +x along z > 0, around the right curve, -x along z < 0 and around the left curve; the
// left half is the right half turned by 180 degrees.
function aim(x: number, z: number): { x: number; z: number } {
  if (x < -HALF || (x <= HALF && z < 0)) {
    const p = aim(-x, -z);
    return { x: -p.x, z: -p.z };
  }
  let a: number; // angle on the right curve, pi/2 at its start and -pi/2 at its end
  if (x <= HALF) {
    if (x + AHEAD <= HALF) return { x: x + AHEAD, z: LANE };
    a = Math.PI / 2 - (x + AHEAD - HALF) / LANE;
  } else {
    a = Math.atan2(z, x - HALF) - AHEAD / LANE;
  }
  if (a < -Math.PI / 2) return { x: HALF - (-Math.PI / 2 - a) * LANE, z: -LANE };
  return { x: HALF + LANE * Math.cos(a), z: LANE * Math.sin(a) };
}

export function start(self: Entity): void {
  self.state.yaw = -Math.PI / 2;
  self.state.speed = 0;
  self.state.go = false;
  self.state.next = 0;
  self.state.passed = 0;
  self.state.laps = 0;
  self.state.started = false;
  self.state.finished = false;
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "go") self.state.go = true;
}

export function onTriggerEnter(self: Entity, other: Entity): void {
  const n = other.name;
  if (!n || !n.startsWith("cp") || self.state.finished) return;
  const i = Number(n.slice(2));
  if (i !== self.state.next) return;
  self.state.next = (i + 1) % 4;
  self.state.passed += 1;
  if (i !== 0) return;
  if (self.state.started) {
    self.state.laps += 1;
    engine.emit("lap", { car: "rival", lap: self.state.laps });
    if (self.state.laps >= LAPS) {
      self.state.finished = true;
      engine.send(engine.find("race")!, "finish", { car: "rival" });
    }
  }
  self.state.started = true;
}

export function update(self: Entity): void {
  const s = self.state;
  const t = self.get("Transform")!;
  const p = t.translation;
  const q = t.rotation;
  const fx = -2 * (q.x * q.z + q.w * q.y);
  const fz = -(1 - 2 * (q.x * q.x + q.y * q.y));
  s.yaw = Math.atan2(-fx, -fz);
  s.speed = self.get("VehicleState")?.speed ?? 0;
  let input = { throttle: 0, brake: 1, steer: 0 };
  if (s.go && !s.finished) {
    const g = aim(p.x, p.z);
    let err = Math.atan2(-(g.x - p.x), -(g.z - p.z)) - s.yaw;
    err = Math.atan2(Math.sin(err), Math.cos(err));
    // Slow for a curve from a little before it until the straight after it.
    const pace = Math.abs(p.x) > HALF - 6 ? CURVE : PACE;
    const steer = Math.max(-1, Math.min(1, -2.0 * err));
    if (s.speed > pace + 1) input = { throttle: 0, brake: 0.6, steer };
    else input = { throttle: s.speed < pace ? 1 : 0, brake: 0, steer };
  }
  self.set("VehicleInput", input);
}
