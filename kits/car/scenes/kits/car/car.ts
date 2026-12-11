// Kit `car` (KIT-19): one arcade car on a `Vehicle`, with drift, a chase camera and lap
// timing along a path of gates. Put this script on the car (`car.prefab.json`); gates are
// sensor boxes named `gate0`, `gate1`, ... placed in driving order along the track
// (`gate.prefab.json`); `gate0` is the start and finish line. Parameters are the starting
// fields of `self.state.car` (ScriptInit); a field left out gets the tuned default below.
// Everything the kit keeps between ticks is in `self.state.car`, so saves, replays and
// hashes see it.
//
// Steering and throttle come from the actions `throttle` and `steer` (the `Vehicle` reads
// them itself); `handbrake` starts a drift. `bot: true` drives the car with a pure-pursuit
// driver through `VehicleInput` instead (a rival, a ghost, a test).
//
// Drift: with `handbrake` held, speed above `drift_speed` and a steering input above
// `drift_steer`, the wheels' `side_grip` drops to `drift_grip` and the car slides; when any
// of the three stops, grip is back. Slip angle is the angle between where the car points and
// where it travels.

export interface Params {
  /** Laps to finish; 0 never finishes. */
  laps: number;
  /** While drifting: `side_grip` takes this value and `grip` this share of the car's own. */
  drift_grip: number;
  drift_traction: number;
  /** Least speed (m/s) and steering (0 to 1) for a drift. */
  drift_speed: number;
  drift_steer: number;
  /** Name of the camera entity to fly behind the car; empty for none. */
  camera: string;
  /** Chase camera: metres behind and above, share of the gap closed per tick, and the share
   *  its heading follows the car's. */
  distance: number;
  height: number;
  smooth: number;
  turn: number;
  /** Name of a `UiText` entity for the lap readout; empty for none. */
  hud: string;
  /** Drive by script: top speed on straights and the share of it kept at a sharp gate. */
  bot: boolean;
  bot_speed: number;
  bot_corner: number;
}

export interface Car {
  p: Params;
  /** Number of gates, counted at start. */
  gates: number;
  /** Next gate to cross, and gates crossed in all. */
  next: number;
  passed: number;
  /** Tick the clock started (gate 0 first crossed), tick the current lap started. */
  t0: number;
  lap_t0: number;
  started: boolean;
  /** Ticks of each finished lap. */
  lap_ticks: number[];
  best: number;
  finished: boolean;
  /** Ticks the clock ran when the race ended. */
  total: number;
  /** The car is in a drift now, ticks it has lasted and its largest slip angle (degrees). */
  drifting: boolean;
  drift_ticks: number;
  drift_slip: number;
  drift_total: number;
  /** The `Vehicle.side_grip` and `Vehicle.grip` the car came with. */
  grip: number;
  grip_fwd: number;
  /** Heading the camera follows (radians). */
  cam_yaw: number;
  yaw: number;
  speed: number;
}

function fill(self: Entity): Car {
  const q = self.state.car ?? {};
  const v = self.get("Vehicle");
  const p: Params = {
    laps: q.laps ?? 3,
    drift_grip: q.drift_grip ?? 0.04,
    drift_traction: q.drift_traction ?? 0.3,
    drift_speed: q.drift_speed ?? 7,
    drift_steer: q.drift_steer ?? 0.3,
    camera: q.camera ?? "camera",
    distance: q.distance ?? 8,
    height: q.height ?? 3.2,
    smooth: q.smooth ?? 0.12,
    turn: q.turn ?? 0.06,
    hud: q.hud ?? "hud",
    bot: q.bot ?? false,
    bot_speed: q.bot_speed ?? 22,
    bot_corner: q.bot_corner ?? 0.55,
  };
  let gates = 0;
  while (engine.find("gate" + gates)) gates += 1;
  const car: Car = {
    p,
    gates,
    next: 0,
    passed: 0,
    t0: 0,
    lap_t0: 0,
    started: false,
    lap_ticks: [],
    best: 0,
    finished: false,
    total: 0,
    drifting: false,
    drift_ticks: 0,
    drift_slip: 0,
    drift_total: 0,
    grip: v ? v.side_grip : 1,
    grip_fwd: v ? v.grip : 1,
    cam_yaw: heading(self),
    yaw: 0,
    speed: 0,
  };
  self.state.car = car;
  return car;
}

/** Heading of the body's forward (-Z) about +Y; 0 faces -Z, positive turns to the left. */
function heading(self: Entity): number {
  const q = self.get("Transform")!.rotation;
  const fx = -2 * (q.x * q.z + q.w * q.y);
  const fz = -(1 - 2 * (q.x * q.x + q.y * q.y));
  return Math.atan2(-fx, -fz);
}

function wrap(a: number): number {
  return Math.atan2(Math.sin(a), Math.cos(a));
}

function gatePos(i: number, n: number): { x: number; z: number } {
  const t = engine.find("gate" + (((i % n) + n) % n))!.get("Transform")!.translation;
  return { x: t.x, z: t.z };
}

export function start(self: Entity): void {
  fill(self);
}

/** A gate is crossed when it is the next one; gate 0 closes a lap. */
export function onTriggerEnter(self: Entity, other: Entity): void {
  const c: Car = self.state.car;
  const n = other.name;
  if (!c || c.finished || !n || !n.startsWith("gate")) return;
  if (Number(n.slice(4)) !== c.next) return;
  c.next = (c.next + 1) % c.gates;
  c.passed += 1;
  if (c.next !== 1) {
    engine.emit("car.gate", { car: self.id, gate: c.passed });
    return;
  }
  // Gate 0 just crossed.
  if (c.started) {
    const ticks = engine.tick - c.lap_t0;
    c.lap_ticks.push(ticks);
    c.best = c.best === 0 || ticks < c.best ? ticks : c.best;
    engine.emit("car.lap", { car: self.id, lap: c.lap_ticks.length, ticks, seconds: ticks * engine.dt, best: c.best });
    if (c.p.laps > 0 && c.lap_ticks.length >= c.p.laps) {
      c.finished = true;
      c.total = engine.tick - c.t0;
      engine.emit("car.finish", { car: self.id, ticks: c.total, seconds: c.total * engine.dt, laps: c.lap_ticks.length });
      self.set("VehicleInput", { throttle: 0, brake: 1, steer: 0 });
      return;
    }
  } else {
    c.started = true;
    c.t0 = engine.tick;
  }
  c.lap_t0 = engine.tick;
}

/** The driver: aims at the next gate, lifts and brakes for the turn after it. */
function drive(self: Entity, c: Car, p: { x: number; z: number }): void {
  const g = gatePos(c.next, c.gates);
  const h = gatePos(c.next + 1, c.gates);
  let err = Math.atan2(-(g.x - p.x), -(g.z - p.z)) - c.yaw;
  err = wrap(err);
  const bend = Math.abs(wrap(Math.atan2(-(h.x - g.x), -(h.z - g.z)) - Math.atan2(-(g.x - p.x), -(g.z - p.z))));
  const pace = c.p.bot_speed * Math.max(c.p.bot_corner, 1 - bend / 0.9);
  const steer = Math.max(-1, Math.min(1, -2 * err));
  let input = { throttle: c.speed < pace ? 1 : 0, brake: 0, steer };
  if (c.speed > pace + 1) input = { throttle: 0, brake: 0.6, steer };
  self.set("VehicleInput", input);
}

/** Starts, holds and ends a drift by the handbrake. */
function drift(self: Entity, c: Car, steer: number): void {
  const v = self.get("Velocity") ?? { x: 0, y: 0, z: 0 };
  const fx = -Math.sin(c.yaw);
  const fz = -Math.cos(c.yaw);
  const along = v.x * fx + v.z * fz;
  const side = v.x * fz - v.z * fx;
  const slip = (Math.abs(Math.atan2(side, Math.abs(along))) * 180) / Math.PI;
  const want = !c.finished && engine.action("handbrake") > 0.5 && c.speed > c.p.drift_speed && Math.abs(steer) > c.p.drift_steer;
  if (want && !c.drifting) {
    c.drifting = true;
    c.drift_ticks = 0;
    c.drift_slip = 0;
    self.patch("Vehicle", { side_grip: c.p.drift_grip, grip: c.grip_fwd * c.p.drift_traction });
    engine.emit("car.drift", { car: self.id });
  } else if (!want && c.drifting) {
    c.drifting = false;
    c.drift_total += c.drift_ticks;
    self.patch("Vehicle", { side_grip: c.grip, grip: c.grip_fwd });
    engine.emit("car.drift_end", { car: self.id, ticks: c.drift_ticks, slip: c.drift_slip });
  }
  if (c.drifting) {
    c.drift_ticks += 1;
    if (slip > c.drift_slip) c.drift_slip = slip;
  }
}

function chase(self: Entity, c: Car, p: { x: number; y: number; z: number }): void {
  if (!c.p.camera) return;
  const cam = engine.find(c.p.camera);
  if (!cam) return;
  c.cam_yaw = wrap(c.cam_yaw + wrap(c.yaw - c.cam_yaw) * c.p.turn);
  const fx = -Math.sin(c.cam_yaw);
  const fz = -Math.cos(c.cam_yaw);
  const t = cam.get("Transform")!;
  const k = c.p.smooth;
  t.translation.x += (p.x - fx * c.p.distance - t.translation.x) * k;
  t.translation.y += (p.y + c.p.height - t.translation.y) * k;
  t.translation.z += (p.z - fz * c.p.distance - t.translation.z) * k;
  cam.set("Transform", t);
  cam.set("LookAt", { target: { x: p.x + fx * 5, y: p.y + 0.5, z: p.z + fz * 5 }, up: { x: 0, y: 1, z: 0 } });
}

function readout(c: Car): void {
  if (!c.p.hud) return;
  const hud = engine.find(c.p.hud);
  if (!hud) return;
  const ui = hud.get("UiText")!;
  const lap = c.p.laps > 0 ? Math.min(c.p.laps, c.lap_ticks.length + 1) : c.lap_ticks.length + 1;
  const time = c.started ? ((c.finished ? c.total : engine.tick - c.t0) * engine.dt).toFixed(1) : "0.0";
  const text = `LAP ${lap}${c.p.laps > 0 ? "/" + c.p.laps : ""}  TIME ${time}  ${Math.round(Math.abs(c.speed) * 3.6)} KM/H${c.drifting ? "  DRIFT" : ""}`;
  if (ui.text !== text) {
    ui.text = text;
    hud.set("UiText", ui);
  }
}

export function update(self: Entity): void {
  const c: Car = self.state.car ?? fill(self);
  const p = self.get("Transform")!.translation;
  c.yaw = heading(self);
  c.speed = self.get("VehicleState")?.speed ?? 0;
  if (c.p.bot) {
    if (!c.finished && c.gates > 1) drive(self, c, p);
    c.drifting = false;
  } else {
    drift(self, c, engine.action("steer"));
  }
  chase(self, c, p);
  readout(c);
}
