// Kit `cameras` (KIT-6): a camera that follows the entity tagged `player` (or another tag).
// Modes: "follow" (behind and above, dead zone, look-ahead), "side" (side-scroller, kept inside
// a room), "top" (from above), "orbit" (turned with the right stick or the mouse, pulled in
// so walls do not hide the player), "first" (at the player's eyes). Shake and cuts arrive as
// messages from any script:
//
//   engine.send(cam, "camera.shake", { amount: 0.6 });        // 0..1, adds up to 1
//   engine.send(cam, "camera.cut", { mode: "orbit", seconds: 0.5 }); // 0 s: a hard cut
//
// Put this script on an entity with `Camera`, `Transform` and `LookAt`
// (`camera.prefab.json`). Parameters are `self.state.camera` (`Params`) in the entity's
// `ScriptInit`; a field left out gets the mode's tuned default. Everything the camera keeps
// between ticks is `self.state.cam`, so saves, replays and hashes see it. The camera moves
// once per tick; with the `FrameInterpolation` resource the window draws it between ticks
// like any body, so it does not judder on fast screens.

export interface Params {
  mode: string;
  /** Tag of the entity to watch (the first one in id order), then a scene name. */
  target: string;
  /** Height above the target's origin that the camera looks at (m). */
  aim_height: number;
  /** Third person: metres from the focus, degrees above it (pitch), and the side it is on
   *  (yaw, degrees; 0 is on +Z looking towards -Z, 90 on +X). */
  distance: number;
  pitch: number;
  yaw: number;
  /** Half the size (m) of the box round the focus that the target moves in freely. */
  dead_zone: number;
  /** The focus leads the target by its speed times this (s), at most `look_ahead_max` m. */
  look_ahead: number;
  look_ahead_max: number;
  /** Time (s) over which the target's speed is averaged for the lead, so a one-tick stall
   *  (a character controller's short step) does not jerk the view. */
  lead_smooth: number;
  /** Time (s) the focus takes to close two thirds of a gap; 0 sticks to it. */
  smooth: number;
  /** Side and top: [min_x, min_y or min_z, max_x, max_y or max_z] the view stays inside;
   *  empty for none. */
  room: number[];
  /** Orbit and follow: pull in in front of walls (a ball of `radius` m from the focus), never
   *  nearer than `min_distance`, and back out over `return` s. */
  collide: boolean;
  radius: number;
  min_distance: number;
  return: number;
  /** Orbit and first person: stick turn rate (degrees/s), mouse degrees per `axis:Mouse`
   *  unit (100 px), and the pitch limits (degrees, + looks down). */
  look_speed: number;
  mouse_degrees: number;
  pitch_min: number;
  pitch_max: number;
  /** First person: eye height above the target's origin (m). */
  eye: number;
  /** Shake at full amount: offset (m), turn (degrees), wobble rate (Hz); the amount falls
   *  by `shake_decay` a second and is felt squared. */
  shake: number;
  shake_turn: number;
  shake_rate: number;
  shake_decay: number;
  /** A target that moves farther than this in one tick is a teleport: cut, do not chase. */
  snap: number;
}

/** Shared tuned defaults; `MODES` below overrides some per mode. */
export const DEFAULTS: Params = {
  mode: "follow",
  target: "player",
  aim_height: 0.5,
  distance: 8,
  pitch: 25,
  yaw: 0,
  dead_zone: 0.6,
  look_ahead: 0.3,
  look_ahead_max: 2.5,
  lead_smooth: 0.25,
  smooth: 0.15,
  room: [],
  collide: true,
  radius: 0.25,
  min_distance: 1,
  return: 0.35,
  look_speed: 150,
  mouse_degrees: 12,
  pitch_min: -30,
  pitch_max: 70,
  eye: 0.6,
  shake: 0.25,
  shake_turn: 2.5,
  shake_rate: 15,
  shake_decay: 1.4,
  snap: 5,
};

/** What each mode changes from `DEFAULTS`. */
export const MODES: Record<string, Partial<Params>> = {
  follow: {},
  side: { distance: 10, pitch: 6, dead_zone: 1, look_ahead: 0.35, collide: false, smooth: 0.2 },
  top: { distance: 16, pitch: 62, dead_zone: 1, look_ahead: 0.2, collide: false, smooth: 0.2 },
  orbit: { distance: 6, pitch: 20, dead_zone: 0, look_ahead: 0, smooth: 0.06 },
  first: { pitch: 0, pitch_min: -85, pitch_max: 85, smooth: 0, collide: false },
};

/** This tick's look input: stick (-1..1, right and up are +) and mouse (`axis:MouseX/Y`
 *  units, right and down are +). */
export interface Look {
  sx: number;
  sy: number;
  mx: number;
  my: number;
}

/** From the actions `look_x`, `look_y`, `mouse_x`, `mouse_y` (cameras.actions.json). */
export function look(): Look {
  return {
    sx: engine.action("look_x"),
    sy: engine.action("look_y"),
    mx: engine.action("mouse_x"),
    my: engine.action("mouse_y"),
  };
}

/** The camera's memory. Focus `f*`, target last tick `t*`, its averaged speed `v*`, orbit or eye angles in degrees,
 *  current wall distance `d`, shake amount and its clock, a running cut's frozen start
 *  (`b*`) and ticks left of it. */
export interface Cam {
  mode: string;
  fx: number; fy: number; fz: number;
  tx: number; ty: number; tz: number;
  vx: number; vz: number;
  yaw: number;
  pitch: number;
  d: number;
  shake: number;
  clock: number;
  bpx: number; bpy: number; bpz: number;
  blx: number; bly: number; blz: number;
  left: number;
  total: number;
  fresh: boolean;
}

export function params(p?: Partial<Params>): Params {
  const mode = p?.mode ?? DEFAULTS.mode;
  return { ...DEFAULTS, ...(MODES[mode] ?? {}), ...(p ?? {}) };
}

export function init(self: Entity): void {
  // Keep what the scene set; the mode's defaults fill the rest.
  self.state.camera = params(self.state.camera);
  if (!self.state.cam) {
    const P: Params = self.state.camera;
    self.state.cam = {
      mode: P.mode, fx: 0, fy: 0, fz: 0, tx: 0, ty: 0, tz: 0, vx: 0, vz: 0, yaw: P.yaw, pitch: P.pitch,
      d: P.distance, shake: 0, clock: 0, bpx: 0, bpy: 0, bpz: 0, blx: 0, bly: 0, blz: 0,
      left: 0, total: 0, fresh: true,
    };
  }
}

/** Ask a camera to shake (`amount` 0..1 is added, capped at 1). */
export function shake(cam: Entity | number, amount: number): void {
  engine.send(cam, "camera.shake", { amount });
}

/** Ask a camera to change mode, blending over `seconds` (0: a hard cut). */
export function cut(cam: Entity | number, mode: string, seconds: number): void {
  engine.send(cam, "camera.cut", { mode, seconds });
}

const RAD = Math.PI / 180;
const clamp = (v: number, lo: number, hi: number) => (v < lo ? lo : v > hi ? hi : v);

function watched(P: Params): Entity | null {
  return engine.tagged(P.target)[0] ?? engine.find(P.target);
}

// Moves `f` the least so that `w` is within `dz` of it.
function dead(f: number, w: number, dz: number): number {
  if (w > f + dz) return w - dz;
  if (w < f - dz) return w + dz;
  return f;
}

// Keeps a view centre inside [lo + half, hi - half], or at the middle of a smaller room.
function room(c: number, lo: number, hi: number, half: number): number {
  return hi - lo <= 2 * half ? (lo + hi) / 2 : clamp(c, lo + half, hi - half);
}

// Half the height of the view `distance` m ahead.
function halfView(self: Entity, distance: number): number {
  const pr: any = self.get("Camera")?.projection;
  if (pr?.Orthographic) return pr.Orthographic.height / 2;
  const fov = pr?.Perspective?.fov_y_degrees ?? 60;
  return distance * Math.tan((fov * RAD) / 2);
}

/** Handles `camera.shake` and `camera.cut`; true when the message was the camera's. */
export function onMessage(self: Entity, m: Message): boolean {
  if (!self.state.cam) init(self);
  const c: Cam = self.state.cam;
  const d = m.detail ?? {};
  if (m.kind === "camera.shake") {
    c.shake = clamp(c.shake + (typeof d.amount === "number" ? d.amount : 0.5), 0, 1);
    return true;
  }
  if (m.kind === "camera.cut") {
    const mode = typeof d.mode === "string" && MODES[d.mode] ? d.mode : c.mode;
    const seconds = typeof d.seconds === "number" ? d.seconds : 0;
    // The new mode's tuned numbers, under what the scene set for this camera.
    // What the scene set is what differs from the old mode's own numbers: `init` filled in
    // every default, so keeping all keys but the old mode's let the defaults of `follow`
    // (which overrides none) win over the new mode's (decision 0881).
    const P: Params = self.state.camera;
    const was: any = params({ mode: P.mode });
    const mine: Partial<Params> = {};
    for (const k of Object.keys(P)) {
      if (k !== "mode" && JSON.stringify((P as any)[k]) !== JSON.stringify(was[k])) (mine as any)[k] = (P as any)[k];
    }
    self.state.camera = { ...DEFAULTS, ...MODES[mode], ...mine, ...(d.params ?? {}), mode };
    // Start where the camera is now: angles from its current view, focus unchanged.
    const t = self.get("Transform")!.translation;
    const l = self.get("LookAt")?.target ?? t;
    const lx = l.x - t.x, ly = l.y - t.y, lz = l.z - t.z;
    const h = Math.sqrt(lx * lx + lz * lz);
    if (mode === "orbit" || mode === "first") {
      c.yaw = Math.atan2(-lx, -lz) / RAD;
      c.pitch = Math.atan2(-ly, h) / RAD;
    } else {
      c.yaw = self.state.camera.yaw;
      c.pitch = self.state.camera.pitch;
    }
    c.d = self.state.camera.distance;
    c.mode = mode;
    const ticks = Math.round(seconds / engine.dt);
    if (ticks > 0) {
      c.bpx = t.x; c.bpy = t.y; c.bpz = t.z;
      c.blx = l.x; c.bly = l.y; c.blz = l.z;
      c.left = ticks;
      c.total = ticks;
    } else {
      c.left = 0;
      c.total = 0;
      c.fresh = true;
    }
    engine.emit("camera.cut", { mode, ticks });
    return true;
  }
  return false;
}

/** One tick: place the camera and its look point. */
export function step(self: Entity, input: Look): void {
  if (!self.state.cam) init(self);
  const P: Params = self.state.camera;
  const c: Cam = self.state.cam;
  const dt = engine.dt;
  const who = watched(P);
  if (!who) return;
  const at = who.get("Transform")!.translation;
  const px = at.x, py = at.y + (P.mode === "first" ? P.eye : P.aim_height), pz = at.z;

  // A teleport (or the first tick) jumps straight there.
  const jx = px - c.tx, jy = py - c.ty, jz = pz - c.tz;
  let snap = c.fresh || jx * jx + jy * jy + jz * jz > P.snap * P.snap;
  if (snap) {
    c.vx = 0;
    c.vz = 0;
  } else {
    const kv = P.lead_smooth > 0 ? 1 - Math.exp(-dt / P.lead_smooth) : 1;
    c.vx += (jx / dt - c.vx) * kv;
    c.vz += (jz / dt - c.vz) * kv;
  }
  c.tx = px; c.ty = py; c.tz = pz;

  // Turning by hand (orbit and first person).
  if (P.mode === "orbit" || P.mode === "first") {
    c.yaw -= input.sx * P.look_speed * dt + input.mx * P.mouse_degrees;
    c.pitch = clamp(c.pitch - input.sy * P.look_speed * dt + input.my * P.mouse_degrees, P.pitch_min, P.pitch_max);
    if (c.yaw > 180) c.yaw -= 360;
    if (c.yaw < -180) c.yaw += 360;
  }
  const cy = Math.cos(c.yaw * RAD), sy = Math.sin(c.yaw * RAD);
  const cp = Math.cos(c.pitch * RAD), sp = Math.sin(c.pitch * RAD);

  let ex: number, ey: number, ez: number; // the eye
  let lx: number, ly: number, lz: number; // where it looks
  if (P.mode === "first") {
    ex = px; ey = py; ez = pz;
    lx = px - sy * cp * 10; ly = py - sp * 10; lz = pz - cy * cp * 10;
    c.fx = px; c.fy = py; c.fz = pz;
  } else {
    // The wanted focus: the target, led along its motion on the ground (along x when side
    // on), then held inside the dead zone.
    const side = P.mode === "side";
    let ax = c.vx * P.look_ahead, az = side ? 0 : c.vz * P.look_ahead;
    const al = Math.sqrt(ax * ax + az * az);
    if (al > P.look_ahead_max) { ax *= P.look_ahead_max / al; az *= P.look_ahead_max / al; }
    const wx = px + ax, wy = py, wz = pz + az;
    if (snap) {
      c.fx = wx; c.fy = wy; c.fz = wz;
    } else {
      const gx = dead(c.fx, wx, P.dead_zone);
      const gy = side ? dead(c.fy, wy, P.dead_zone) : wy;
      const gz = side ? wz : dead(c.fz, wz, P.dead_zone);
      const k = P.smooth > 0 ? 1 - Math.exp(-dt / P.smooth) : 1;
      c.fx += (gx - c.fx) * k; c.fy += (gy - c.fy) * k; c.fz += (gz - c.fz) * k;
    }
    if (P.room.length === 4) {
      const hv = halfView(self, P.distance);
      if (side) {
        c.fx = room(c.fx, P.room[0], P.room[2], hv * engine.screen.aspect);
        c.fy = room(c.fy, P.room[1], P.room[3], hv);
      } else {
        c.fx = room(c.fx, P.room[0], P.room[2], hv * engine.screen.aspect);
        c.fz = room(c.fz, P.room[1], P.room[3], hv);
      }
    }
    // From the focus out along yaw and pitch, pulled in where a wall is in the way.
    const ox = sy * cp, oy = sp, oz = cy * cp;
    let want = P.distance;
    if (P.collide) {
      const hit = engine.shapeCast({ Ball: { radius: P.radius } }, { x: c.fx, y: c.fy, z: c.fz }, { x: ox, y: oy, z: oz }, P.distance, { exclude: who, skipSensors: true });
      if (hit) want = Math.max(P.min_distance, Math.min(P.distance, hit.distance));
    }
    if (snap || want < c.d || P.return <= 0) c.d = want;
    else c.d += (want - c.d) * (1 - Math.exp(-dt / P.return));
    ex = c.fx + ox * c.d; ey = c.fy + oy * c.d; ez = c.fz + oz * c.d;
    lx = c.fx; ly = c.fy; lz = c.fz;
  }

  // Shake: smooth noise per axis, scaled by the amount squared.
  if (c.shake > 0) {
    c.clock += 1;
    const t = c.clock * dt * P.shake_rate, a = c.shake * c.shake;
    const n = (i: number) => engine.noise2(t, i * 7.31, 61);
    const dist = Math.sqrt((lx - ex) ** 2 + (ly - ey) ** 2 + (lz - ez) ** 2);
    const turn = Math.tan(P.shake_turn * RAD) * dist;
    ex += n(1) * P.shake * a; ey += n(2) * P.shake * a; ez += n(3) * P.shake * a;
    lx += n(4) * turn * a; ly += n(5) * turn * a; lz += n(6) * turn * a;
    c.shake = Math.max(0, c.shake - P.shake_decay * dt);
    if (c.shake === 0) c.clock = 0;
  }

  // A soft cut: from the frozen start towards the live place, eased.
  if (c.left > 0) {
    c.left -= 1;
    const s = engine.ease("CubicInOut", 1 - c.left / c.total);
    ex = c.bpx + (ex - c.bpx) * s; ey = c.bpy + (ey - c.bpy) * s; ez = c.bpz + (ez - c.bpz) * s;
    lx = c.blx + (lx - c.blx) * s; ly = c.bly + (ly - c.bly) * s; lz = c.blz + (lz - c.blz) * s;
    snap = false;
  }

  self.patch("Transform", { translation: { x: ex, y: ey, z: ez } });
  self.set("LookAt", { target: { x: lx, y: ly, z: lz }, up: { x: 0, y: 1, z: 0 } });
  if (snap) {
    // Drawn at once, not slid there between ticks (FrameInterpolation).
    self.set("MotionSnap", { count: (self.get("MotionSnap")?.count ?? 0) + 1 });
  }
  c.fresh = false;
}

export function start(self: Entity): void {
  init(self);
}

export function update(self: Entity): void {
  step(self, look());
}
