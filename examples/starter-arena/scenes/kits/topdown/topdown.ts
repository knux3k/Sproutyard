// Kit `topdown` (KIT-8): top-down and twin-stick movement on a 3D `CharacterController`.
// Move with the left stick or keys, aim with the right stick or the pointer, dodge.
// Put this script on the character (`player.prefab.json`), or import it into your own:
//
//   import * as topdown from "../kits/topdown/topdown";  // relative to your script
//   export function start(self: Entity) { topdown.init(self); }
//   export function update(self: Entity) { topdown.drive(self, topdown.pad()); }
//
// The ground is the X/Z plane, seen from above: stick up is -Z (away from a camera south of
// the arena). Parameters are the fields of `self.state.topdown` (`Params`), set in the
// entity's `ScriptInit`; missing ones get the tuned defaults. Movement state is
// `self.state.move`. The kit writes `MoveIntent` (so `CharacterController.speed` must be at
// least `dodge_speed`) and turns the body so its local +Z points along the aim (the weapons
// kit fires along local +Z by default).

export interface Params {
  /** Top speed (m/s) and how fast it is reached and lost (m/s²). */
  speed: number;
  accel: number;
  decel: number;
  /** Snap movement, and a dodge's direction, to the eight compass directions. */
  eight_way: boolean;
  /** Stick lengths below these count as centred. */
  dead_zone: number;
  aim_dead_zone: number;
  /** Where the aim comes from: "auto" (the right stick or the pointer, whichever moved
   *  last; the movement until either does), "stick", "pointer" or "move". */
  aim: string;
  /** Height above the body's origin of the plane the pointer's ray is cut with. */
  aim_height: number;
  /** Dodge: speed, length and the wait after one before the next (dodge_speed 0 = no dodge).
   *  It goes along the movement, or along the aim when standing still. */
  dodge_speed: number;
  dodge_seconds: number;
  dodge_cooldown: number;
}

/** The tuned defaults: full speed after 0.12 s, stopped after 0.09 s; a dodge covers about
 *  2.9 m in 0.18 s and can follow 0.5 s after the last. */
export const DEFAULTS: Params = {
  speed: 6,
  accel: 50,
  decel: 70,
  eight_way: false,
  dead_zone: 0.2,
  aim_dead_zone: 0.3,
  aim: "auto",
  aim_height: 0,
  dodge_speed: 16,
  dodge_seconds: 0.18,
  dodge_cooldown: 0.5,
};

/** Movement state, in `self.state.move` so saves, replays and hashes see it. `aim` is a unit
 *  direction on the ground; `from` is what set it last ("", "stick", "pointer", "move");
 *  `px`, `py` the pointer a tick ago; counters are in ticks. */
export interface Move {
  vx: number;
  vz: number;
  ax: number;
  az: number;
  from: string;
  px: number;
  py: number;
  dodge: number;
  dx: number;
  dz: number;
  wait: number;
}

/** This tick's controls: movement `mx`, `my` and stick aim `ax`, `ay` (-1..1, up is +),
 *  `dodge` went down this tick. */
export interface Pad {
  mx: number;
  my: number;
  ax: number;
  ay: number;
  dodge: boolean;
}

/** Controls from the actions `move_x`, `move_y`, `aim_x`, `aim_y`, `dodge`
 *  (topdown.actions.json). */
export function pad(): Pad {
  return {
    mx: engine.action("move_x"),
    my: engine.action("move_y"),
    ax: engine.action("aim_x"),
    ay: engine.action("aim_y"),
    dodge: engine.justPressed("dodge"),
  };
}

export function params(p?: Partial<Params>): Params {
  return { ...DEFAULTS, ...(p ?? {}) };
}

export function fresh(): Move {
  const p = engine.pointer;
  return { vx: 0, vz: 0, ax: 0, az: 1, from: "", px: p.x, py: p.y, dodge: 0, dx: 0, dz: 0, wait: 0 };
}

export function init(self: Entity): void {
  self.state.topdown = params(self.state.topdown);
  if (!self.state.move) self.state.move = fresh();
}

/** True while a dodge runs (a game can skip damage then). */
export function dodging(self: Entity): boolean {
  return (self.state.move?.dodge ?? 0) > 0;
}

/** The aim as a unit direction on the ground, {x, z}. */
export function aim(self: Entity): { x: number; z: number } {
  const m: Move | undefined = self.state.move;
  return m ? { x: m.ax, z: m.az } : { x: 0, z: 1 };
}

const ticks = (seconds: number, dt: number) => Math.round(seconds / dt);

// A stick (x right, y up) as a ground direction (x, z), length at most 1, zero inside the
// dead zone, snapped to eight directions when asked.
function ground(x: number, y: number, dead: number, eight: boolean): [number, number] {
  let gx = x, gz = -y;
  const l = Math.sqrt(gx * gx + gz * gz);
  if (!(l >= dead) || l === 0) return [0, 0];
  if (l > 1) { gx /= l; gz /= l; }
  if (eight) {
    const a = Math.round(Math.atan2(gz, gx) / (Math.PI / 4)) * (Math.PI / 4);
    const k = Math.min(l, 1);
    // Axis directions get exact zeros (cos of a right angle is 6e-17, not 0).
    gx = Math.abs(Math.cos(a)) < 1e-9 ? 0 : Math.cos(a) * k;
    gz = Math.abs(Math.sin(a)) < 1e-9 ? 0 : Math.sin(a) * k;
  }
  return [gx, gz];
}

// Where the pointer's ray meets the plane `h` above the body: the direction from the body,
// or null when the ray runs away from the plane or ends on the body.
function pointerAim(at: Vec3, h: number): [number, number] | null {
  const p = engine.pointer;
  const r = engine.screenRay(p.x, p.y);
  if (r === null || Math.abs(r.direction.y) < 1e-6) return null;
  const t = (at.y + h - r.origin.y) / r.direction.y;
  if (t <= 0) return null;
  const dx = r.origin.x + r.direction.x * t - at.x;
  const dz = r.origin.z + r.direction.z * t - at.z;
  const l = Math.sqrt(dx * dx + dz * dz);
  return l < 0.05 ? null : [dx / l, dz / l];
}

/** One tick: aim, dodge, accelerate, hand the velocity to physics, face the aim.
 *  Events: topdown.dodge {x, z}. */
export function drive(self: Entity, c: Pad): void {
  if (!self.state.move) init(self);
  const P: Params = self.state.topdown;
  const m: Move = self.state.move;
  const dt = engine.dt;
  const at = self.get("Transform")!.translation;
  const [mx, mz] = ground(c.mx, c.my, P.dead_zone, P.eight_way);

  // Aim. The pointer counts once it moves (a resting cursor does not take over from the
  // stick), and then keeps aiming at the spot under it while the body moves.
  const p = engine.pointer;
  const moved = p.x !== m.px || p.y !== m.py;
  m.px = p.x;
  m.py = p.y;
  const [sx, sz] = ground(c.ax, c.ay, P.aim_dead_zone, false);
  const stick = (sx !== 0 || sz !== 0) && (P.aim === "auto" || P.aim === "stick");
  if (stick) {
    const l = Math.sqrt(sx * sx + sz * sz);
    m.ax = sx / l;
    m.az = sz / l;
    m.from = "stick";
  } else if ((P.aim === "pointer" || P.aim === "auto") && (moved || m.from === "pointer") && p.inside) {
    const d = pointerAim(at, P.aim_height);
    if (d) {
      m.ax = d[0];
      m.az = d[1];
      m.from = "pointer";
    }
  } else if ((P.aim === "move" || (P.aim === "auto" && m.from === "")) && (mx !== 0 || mz !== 0)) {
    const l = Math.sqrt(mx * mx + mz * mz);
    m.ax = mx / l;
    m.az = mz / l;
  }

  // Dodge: a fixed speed for a fixed time, then back to running speed; steering waits.
  if (m.wait > 0) m.wait -= 1;
  if (P.dodge_speed > 0 && c.dodge && m.dodge === 0 && m.wait === 0) {
    let dx = mx, dz = mz;
    if (dx === 0 && dz === 0) [dx, dz] = P.eight_way ? ground(m.ax, -m.az, 0, true) : [m.ax, m.az];
    const l = Math.sqrt(dx * dx + dz * dz);
    if (l > 0) {
      m.dx = dx / l;
      m.dz = dz / l;
      m.dodge = Math.max(1, ticks(P.dodge_seconds, dt));
      m.wait = m.dodge + ticks(P.dodge_cooldown, dt);
      engine.emit("topdown.dodge", { x: m.dx, z: m.dz });
    }
  }
  const vx = m.vx, vz = m.vz;
  if (m.dodge > 0) {
    m.dodge -= 1;
    const s = m.dodge > 0 ? P.dodge_speed : Math.min(P.dodge_speed, P.speed);
    m.vx = m.dx * s;
    m.vz = m.dz * s;
  } else {
    // Towards the wanted velocity by at most accel (or decel when letting go) times dt.
    const tx = mx * P.speed, tz = mz * P.speed;
    const ex = tx - m.vx, ez = tz - m.vz;
    const e = Math.sqrt(ex * ex + ez * ez);
    const step = (tx === 0 && tz === 0 ? P.decel : P.accel) * dt;
    if (e <= step) {
      m.vx = tx;
      m.vz = tz;
    } else {
      m.vx += (ex / e) * step;
      m.vz += (ez / e) * step;
    }
  }
  // Physics keeps MoveIntent until it is set again, and caps it at the controller's speed.
  if (m.vx !== vx || m.vz !== vz) self.set("MoveIntent", { velocity: { x: m.vx, y: 0, z: m.vz }, jump: false });
  face(self, m.ax, m.az);
}

// Turns the body about +Y so its local +Z points along (x, z). Written only on a change.
function face(self: Entity, x: number, z: number): void {
  const half = Math.atan2(x, z) / 2;
  const q = { x: 0, y: Math.sin(half), z: 0, w: Math.cos(half) };
  const r = self.get("Transform")!.rotation;
  if (Math.abs(r.y - q.y) > 1e-6 || Math.abs(r.w - q.w) > 1e-6) self.patch("Transform", { rotation: q });
}

export function start(self: Entity): void {
  init(self);
}

export function update(self: Entity): void {
  drive(self, pad());
}
