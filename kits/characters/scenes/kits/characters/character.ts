// Kit `characters` (KIT-9): a first-person or third-person character on a 3D
// `CharacterController` with `CharacterOptions`: walk, run, crouch, jump, look with the
// mouse and the right stick, steps and slopes, and an interact ray. First and third person
// are two set-ups of this one script (`view` in the parameters):
//
//   first: the body turns with the look; the child with a `Camera` is the eye, pitched by
//          the look and lowered by a crouch (`first.prefab.json`).
//   third: the body turns towards where it moves, which is relative to the look; the child
//          with a `Model` is drawn, squashed to the crouch height (`third.prefab.json`).
//
// Put this script on the character, or import it into your own (the locomotion kit's knight
// is fed this way: call its `drive(self)` after `step`, since the kit sets `CharacterInput`):
//
//   import * as character from "../kits/characters/character";  // relative to your script
//   export function start(self: Entity) { character.init(self); }
//   export function update(self: Entity) { character.step(self, character.pad()); }
//
// The look is the character's own (`self.state.ch.yaw`, `pitch`, degrees, pitch + looks
// down), or, with `look_from` naming a camera of the cameras kit (orbit or first mode), that
// camera's angles: give the camera a lower id than the character so it turns first.
//
// The engine builds a character's collider once, so the body is the crouched capsule all
// the time and the kit keeps the standing head (from the crouch height up to `height`) out
// of the world with shape casts: it slides along what the head meets, stops a jump under a
// ceiling, and stands up only where the head fits.
//
// Parameters are the fields of `self.state.character` (`Params`) in the entity's
// `ScriptInit`; missing ones get the tuned defaults. Everything kept between ticks is
// `self.state.ch`. The eye child (the one with a Camera) and the model child (a Model, no
// Camera) are found once, at the first tick; add them before then.

export interface Params {
  /** "first" or "third" (see above). */
  view: string;
  /** Ground speeds (m/s) and how fast they are reached and lost (m/s²); in the air the
   *  input steers by `air_accel` and nothing slows the body. */
  walk_speed: number;
  run_speed: number;
  crouch_speed: number;
  accel: number;
  decel: number;
  air_accel: number;
  /** Stick lengths below this count as centred. */
  dead_zone: number;
  /** Jump: height of the apex above the take-off (m) and the time to reach it (s); they
   *  set `CharacterController.gravity` and `jump_speed`. */
  jump_height: number;
  jump_apex_seconds: number;
  /** Standing and crouched heights and eye heights above the feet (m); the collider must be
   *  a capsule of the crouched height (`radius` its radius). */
  height: number;
  crouch_height: number;
  radius: number;
  eye: number;
  crouch_eye: number;
  /** Seconds the eye and the drawn body take to go down or up; hold or toggle crouch. */
  crouch_seconds: number;
  crouch_toggle: boolean;
  /** Steps (m), slopes (degrees) and snapping (m), written to `CharacterOptions`. */
  step_height: number;
  step_min_width: number;
  max_climb_slope: number;
  min_slide_slope: number;
  snap_distance: number;
  /** Look: stick turn rate (degrees/s), mouse degrees per `axis:Mouse` unit (100 px), pitch
   *  limits (degrees, + looks down), and a cameras-kit camera to take the look from. */
  look_speed: number;
  mouse_degrees: number;
  pitch_min: number;
  pitch_max: number;
  look_from: string;
  /** Third person: how fast the body turns towards its motion (degrees/s). */
  turn_speed: number;
  /** Interact ray: reach from the eye (m), the tag a thing needs to be found ("" any
   *  solid), and in third person how far the ray looks down from the facing (degrees). */
  reach: number;
  interact_tag: string;
  tilt: number;
}

/** The tuned defaults: walk 4 m/s reached in 0.1 s, run 6.5, crouch 2; a jump rises 1 m in
 *  0.38 s (gravity 13.85 m/s², take-off 5.26 m/s) and clears 3 m at a walk; a 1.8 m body
 *  crouches to 1.1 m in 0.15 s; steps up to 0.35 m, slopes up to 45 degrees. */
export const DEFAULTS: Params = {
  view: "first",
  walk_speed: 4,
  run_speed: 6.5,
  crouch_speed: 2,
  accel: 40,
  decel: 50,
  air_accel: 10,
  dead_zone: 0.15,
  jump_height: 1,
  jump_apex_seconds: 0.38,
  height: 1.8,
  crouch_height: 1.1,
  radius: 0.3,
  eye: 1.65,
  crouch_eye: 0.95,
  crouch_seconds: 0.15,
  crouch_toggle: false,
  step_height: 0.35,
  step_min_width: 0.2,
  max_climb_slope: 45,
  min_slide_slope: 50,
  snap_distance: 0.3,
  look_speed: 150,
  mouse_degrees: 12,
  pitch_min: -85,
  pitch_max: 85,
  look_from: "",
  turn_speed: 720,
  reach: 2,
  interact_tag: "usable",
  tilt: 20,
};

/** This tick's controls: movement (-1..1, right and forward are +), look stick (right and
 *  up are +), mouse (`axis:Mouse` units, right and down are +), held run and crouch, and
 *  jump, interact and crouch went down this tick. */
export interface Pad {
  mx: number;
  my: number;
  sx: number;
  sy: number;
  lx: number;
  ly: number;
  run: boolean;
  crouch: boolean;
  crouch_down: boolean;
  jump: boolean;
  interact: boolean;
}

/** From the actions of `characters.actions.json`. */
export function pad(): Pad {
  return {
    mx: engine.action("move_x"),
    my: engine.action("move_y"),
    sx: engine.action("look_x"),
    sy: engine.action("look_y"),
    lx: engine.action("mouse_x"),
    ly: engine.action("mouse_y"),
    run: engine.pressed("run"),
    crouch: engine.pressed("crouch"),
    crouch_down: engine.justPressed("crouch"),
    jump: engine.justPressed("jump"),
    interact: engine.justPressed("interact"),
  };
}

/** What the kit keeps: ground velocity `vx`, `vz` (m/s), look `yaw`, `pitch` and body
 *  facing `face` (degrees), crouch wanted and crouched, the drawn height now (m), grounded
 *  and vertical speed last tick, the thing in reach (0: none), the model child's standing
 *  offset `my0`, the eye and model children's ids (0: none). */
export interface Ch {
  vx: number;
  vz: number;
  yaw: number;
  pitch: number;
  face: number;
  want: boolean;
  crouched: boolean;
  h: number;
  grounded: boolean;
  vy: number;
  focus: number;
  my0: number;
  eye: number;
  model: number;
}

export function params(p?: Partial<Params>): Params {
  return { ...DEFAULTS, ...(p ?? {}) };
}

const RAD = Math.PI / 180;
const SKIN = 0.02;
const clamp = (v: number, lo: number, hi: number) => (v < lo ? lo : v > hi ? hi : v);

// The body's facing from its rotation (a turn about +Y), in degrees.
function facing(self: Entity): number {
  const r = self.get("Transform")!.rotation;
  return (2 * Math.atan2(r.y, r.w)) / RAD;
}

export function init(self: Entity): void {
  const P = params(self.state.character);
  if (self.state.ch) return;
  const g = (2 * P.jump_height) / (P.jump_apex_seconds * P.jump_apex_seconds);
  self.patch("CharacterController", {
    speed: Math.max(P.walk_speed, P.run_speed, P.crouch_speed),
    gravity: g,
    jump_speed: g * P.jump_apex_seconds,
  });
  self.set("CharacterOptions", {
    ride_platforms: true,
    keep_platform_velocity: true,
    step_height: P.step_height,
    step_min_width: P.step_min_width,
    max_climb_slope: P.max_climb_slope,
    min_slide_slope: P.min_slide_slope,
    snap_distance: P.snap_distance,
  });
  if (!self.has("CharacterInput")) self.set("CharacterInput", { move_x: 0, move_forward: 0, jump: false });
  const kids = self.children;
  const e = kids.find((c) => c.has("Camera"));
  const m = kids.find((c) => c.has("Model") && !c.has("Camera"));
  const f = facing(self);
  self.state.ch = {
    vx: 0, vz: 0, yaw: f, pitch: 0, face: f, want: false, crouched: false, h: P.height,
    grounded: true, vy: 0, focus: 0, my0: m ? m.get("ChildOf")!.translation.y : 0,
    eye: e ? e.id : 0, model: m ? m.id : 0,
  };
}

// A child found at the first tick, while it is still there.
const child = (id: number): Entity | null => (id ? engine.entity(id) : null);

// The standing head: a capsule from just above the crouched body to the full height, as a
// query shape and its centre above the body's origin.
function head(P: Params): { shape: QueryShape; up: number } {
  const r = P.radius - SKIN;
  const len = P.height - P.crouch_height - SKIN;
  const up = P.crouch_height / 2 + SKIN + len / 2;
  const hh = len / 2 - r;
  return { shape: hh > 0 ? { Capsule: { half_height: hh, radius: r } } : { Ball: { radius: Math.min(r, len / 2) } }, up };
}

/** True when the standing head fits where the body is now. */
export function canStand(self: Entity): boolean {
  const P = params(self.state.character);
  const at = self.get("Transform")!.translation;
  const hd = head(P);
  return engine.overlap(hd.shape, { x: at.x, y: at.y + hd.up, z: at.z }, { exclude: self }).length === 0;
}

/** The entity in reach under the view, or null. */
export function focus(self: Entity): Entity | null {
  const id = self.state.ch?.focus ?? 0;
  return id ? engine.entity(id) : null;
}

/** One tick: look, crouch, move, jump, turn the body and the eye, find what is in reach.
 *  Events: character.jump, character.land {speed}, character.crouch {on},
 *  character.focus {entity}, character.interact {entity}; message `interact` to the thing. */
export function step(self: Entity, c: Pad): void {
  if (!self.state.ch) init(self);
  const P = params(self.state.character);
  const ch: Ch = self.state.ch;
  const dt = engine.dt;
  const at = self.get("Transform")!.translation;
  const st = self.get("CharacterState");
  const grounded = st ? st.grounded : true;
  if (grounded && !ch.grounded) engine.emit("character.land", { speed: Math.round(-ch.vy * 100) / 100 });
  ch.grounded = grounded;
  ch.vy = st ? st.vertical_velocity : 0;

  // Look: from a camera of the cameras kit, or our own.
  const cam = P.look_from ? engine.find(P.look_from) : null;
  const ca = cam?.state?.cam;
  if (ca) {
    ch.yaw = ca.yaw;
    ch.pitch = ca.pitch;
  } else {
    ch.yaw -= c.sx * P.look_speed * dt + c.lx * P.mouse_degrees;
    ch.pitch = clamp(ch.pitch - c.sy * P.look_speed * dt + c.ly * P.mouse_degrees, P.pitch_min, P.pitch_max);
    if (ch.yaw > 180) ch.yaw -= 360;
    if (ch.yaw < -180) ch.yaw += 360;
  }

  // Crouch: wanted by hold or toggle; standing up waits for room over the head.
  ch.want = P.crouch_toggle ? (c.crouch_down ? !ch.want : ch.want) : c.crouch;
  if (ch.want && !ch.crouched) {
    ch.crouched = true;
    engine.emit("character.crouch", { on: true });
  } else if (!ch.want && ch.crouched && canStand(self)) {
    ch.crouched = false;
    engine.emit("character.crouch", { on: false });
  }

  // Wanted velocity on the ground, relative to the look.
  let mx = c.mx, my = c.my;
  const ml = Math.sqrt(mx * mx + my * my);
  if (ml < P.dead_zone) { mx = 0; my = 0; } else if (ml > 1) { mx /= ml; my /= ml; }
  const sy = Math.sin(ch.yaw * RAD), cy = Math.cos(ch.yaw * RAD);
  const speed = ch.crouched ? P.crouch_speed : c.run ? P.run_speed : P.walk_speed;
  const tx = (cy * mx - sy * my) * speed, tz = (-sy * mx - cy * my) * speed;
  const ex = tx - ch.vx, ez = tz - ch.vz;
  const e = Math.sqrt(ex * ex + ez * ez);
  const still = mx === 0 && my === 0;
  const rate = grounded ? (still ? P.decel : P.accel) : still ? 0 : P.air_accel;
  if (e <= rate * dt) { ch.vx = tx; ch.vz = tz; } else { ch.vx += (ex / e) * rate * dt; ch.vz += (ez / e) * rate * dt; }

  // The standing head slides along what it meets and stops a rise under a ceiling.
  const hd = head(P);
  const hc = { x: at.x, y: at.y + hd.up, z: at.z };
  const v = Math.sqrt(ch.vx * ch.vx + ch.vz * ch.vz);
  if (!ch.crouched && v > 0) {
    const hit = engine.shapeCast(hd.shape, hc, { x: ch.vx / v, y: 0, z: ch.vz / v }, v * dt + SKIN, { exclude: self, skipSensors: true });
    if (hit) {
      const nl = Math.sqrt(hit.normal.x * hit.normal.x + hit.normal.z * hit.normal.z);
      const nx = nl > 1e-6 ? hit.normal.x / nl : -ch.vx / v, nz = nl > 1e-6 ? hit.normal.z / nl : -ch.vz / v;
      const into = ch.vx * nx + ch.vz * nz;
      if (into < 0) { ch.vx -= into * nx; ch.vz -= into * nz; }
    }
  }
  let jump = c.jump && grounded;
  const rise = jump ? P.jump_height : ch.vy > 0 ? ch.vy * dt : 0;
  if (!ch.crouched && rise > 0 && engine.shapeCast(hd.shape, hc, { x: 0, y: 1, z: 0 }, rise + SKIN, { exclude: self, skipSensors: true })) {
    if (jump) jump = false;
    else self.patch("CharacterState", { vertical_velocity: 0 });
  }
  if (jump) engine.emit("character.jump", {});

  // Facing: the look in first person, the motion in third.
  if (P.view === "third") {
    if (v > 0.1) {
      const want = Math.atan2(-ch.vx, -ch.vz) / RAD;
      let d = want - ch.face;
      while (d > 180) d -= 360;
      while (d < -180) d += 360;
      const turn = P.turn_speed * dt;
      ch.face += clamp(d, -turn, turn);
      if (ch.face > 180) ch.face -= 360;
      if (ch.face < -180) ch.face += 360;
    }
  } else {
    ch.face = ch.yaw;
  }
  const half = (ch.face * RAD) / 2;
  const r = self.get("Transform")!.rotation;
  const q = { x: 0, y: Math.sin(half), z: 0, w: Math.cos(half) };
  if (Math.abs(r.y - q.y) > 1e-7 || Math.abs(r.w - q.w) > 1e-7) self.patch("Transform", { rotation: q });

  // The velocity in the body's own frame, as a share of the controller's speed.
  const fs = Math.sin(ch.face * RAD), fc = Math.cos(ch.face * RAD);
  const top = self.get("CharacterController")!.speed;
  self.set("CharacterInput", {
    move_x: (ch.vx * fc - ch.vz * fs) / top,
    move_forward: (-ch.vx * fs - ch.vz * fc) / top,
    jump,
  });

  // The drawn height eases to the crouch or back; the eye and the model follow it.
  const goal = ch.crouched ? P.crouch_height : P.height;
  const ease = P.crouch_seconds > 0 ? ((P.height - P.crouch_height) * dt) / P.crouch_seconds : Infinity;
  ch.h = goal > ch.h ? Math.min(goal, ch.h + ease) : Math.max(goal, ch.h - ease);
  const k = (ch.h - P.crouch_height) / (P.height - P.crouch_height);
  const eyeUp = P.crouch_eye + (P.eye - P.crouch_eye) * k - P.crouch_height / 2;
  const eye = child(ch.eye);
  if (eye) {
    const a = (-ch.pitch * RAD) / 2;
    const want = { x: 0, y: eyeUp, z: 0 };
    const rot = { x: Math.sin(a), y: 0, z: 0, w: Math.cos(a) };
    const o = eye.get("ChildOf")!;
    if (o.translation.y !== want.y || o.rotation.x !== rot.x || o.rotation.w !== rot.w) eye.patch("ChildOf", { translation: want, rotation: rot });
  }
  const m = child(ch.model);
  if (m) {
    const s = ch.h / P.height, feet = -P.crouch_height / 2;
    const y = feet + (ch.my0 - feet) * s;
    const o = m.get("ChildOf")!;
    if (o.scale.y !== s || o.translation.y !== y) m.patch("ChildOf", { scale: { y: s }, translation: { y } });
  }

  // Interact ray from the eye: along the look in first person, along the facing (tilted
  // down) in third.
  const pitch = P.view === "third" ? P.tilt : ch.pitch;
  const fy = P.view === "third" ? ch.face : ch.yaw;
  const cp = Math.cos(pitch * RAD);
  const dir = { x: -Math.sin(fy * RAD) * cp, y: -Math.sin(pitch * RAD), z: -Math.cos(fy * RAD) * cp };
  const hit = engine.raycast({ x: at.x, y: at.y + eyeUp, z: at.z }, dir, P.reach, self);
  const found = hit && (P.interact_tag === "" || hit.entity.hasTag(P.interact_tag)) ? hit.entity.id : 0;
  if (found !== ch.focus) {
    ch.focus = found;
    engine.emit("character.focus", { entity: found });
  }
  if (c.interact && found) {
    engine.emit("character.interact", { entity: found });
    if (hit!.entity.has("Script")) engine.send(hit!.entity, "interact", {});
  }
}

export function start(self: Entity): void {
  init(self);
}

export function update(self: Entity): void {
  step(self, pad());
}
