// Kit `platformer` (KIT-7): side-view platformer movement on a 2D `CharacterController`.
// Put this script on the character (`player.prefab.json`), or import it into your own:
//
//   import * as platformer from "../kits/platformer/platformer";  // relative to your script
//   export function start(self: Entity) { platformer.init(self); }
//   export function update(self: Entity) { platformer.drive(self, platformer.pad()); }
//
// Parameters are the fields of `self.state.platformer` (move.ts `Params`), set in the
// entity's `ScriptInit`; missing ones get the tuned defaults. Movement state is
// `self.state.move`. The kit owns horizontal speed and gravity: it writes `MoveIntent`
// (so `CharacterController.speed` must be at least `dash_speed`) and
// `CharacterState.vertical_velocity`, and sets `CharacterController.gravity` to 0.
import * as move from "./move";

/** Controls from the actions `move_x`, `jump` and `dash` (platformer.actions.json). */
export function pad(): move.Pad {
  return {
    x: Math.max(-1, Math.min(1, engine.action("move_x"))),
    held: engine.pressed("jump"),
    pressed: engine.justPressed("jump"),
    dash: engine.justPressed("dash"),
  };
}

/** Fills the parameters with defaults and starts the movement state. The kit owns gravity,
 *  so a controller's own gravity is set to 0 here. */
export function init(self: Entity): void {
  self.state.platformer = move.params(self.state.platformer);
  if (!self.state.move) self.state.move = move.fresh();
  if (self.state.air === undefined) self.state.air = 0;
  if (!self.state.at) {
    const t = self.get("Transform")!.translation;
    self.state.at = { x: t.x, y: t.y, wall: 0 };
  }
  const cc = self.get("CharacterController");
  if (cc && cc.gravity !== 0) {
    cc.gravity = 0;
    self.set("CharacterController", cc);
  }
}

// Sweeps a box a little smaller than the body 8 cm along (dx, dy): true on a wall there
// (dx) or a ceiling (dy). One-way platforms are passed from the side and below, so they are
// neither.
function blockedAt(self: Entity, at: Vec3, dx: number, dy: number): boolean {
  const shape: any = self.get("Collider")?.shape ?? {};
  const c = shape.Cuboid, k = shape.Capsule, b = shape.Ball;
  const hx = c ? c.half_extents.x : k ? k.radius : b ? b.radius : 0.3;
  const hy = c ? c.half_extents.y : k ? k.half_height + k.radius : b ? b.radius : 0.45;
  const half: [number, number, number] = dx !== 0 ? [hx - 0.02, hy - 0.1, 0.5] : [hx - 0.05, hy - 0.02, 0.5];
  const hit = engine.shapeCast({ Cuboid: { half_extents: half } }, at, { x: dx, y: dy, z: 0 }, 0.08, { exclude: self, skipSensors: true });
  if (hit === null || hit.entity.has("OneWay")) return false;
  return dx !== 0 ? Math.abs(hit.normal.x) > 0.7 : hit.normal.y < -0.7;
}

/** What the body touches now. Ground comes from physics. A wall or a ceiling is looked for
 *  only when the last move went less than half as far as its speed asked, or, still in the
 *  air, against the wall touched last tick (a wall slide); then one shape cast says whether
 *  something is there (the controller can also stall for a tick on flat ground). `at` holds
 *  where the body was a tick ago and the wall it touched. */
export function touch(self: Entity, m: move.Move, at: { x: number; y: number; wall: number }): move.Touch {
  const ground = self.get("CharacterState")?.grounded ?? false;
  const now = self.get("Transform")!.translation;
  const dt = engine.dt;
  const side = m.vx > 0 ? 1 : m.vx < 0 ? -1 : 0;
  let wall = 0;
  if (side !== 0) {
    if ((now.x - at.x) * side < Math.abs(m.vx) * dt * 0.5 && blockedAt(self, now, side, 0)) wall = side;
  } else if (!ground && at.wall !== 0 && blockedAt(self, now, at.wall, 0)) wall = at.wall;
  const ceiling = !ground && m.vy > 0 && now.y - at.y < m.vy * dt * 0.5 && blockedAt(self, now, 0, 1);
  at.x = now.x;
  at.y = now.y;
  at.wall = wall;
  return { ground, wall, ceiling };
}

/** One tick: reads what the body touches, runs the rules, hands the speeds to physics.
 *  Events: platformer.jump, platformer.wall_jump, platformer.dash, platformer.land (after
 *  3 ticks or more in the air). */
export function drive(self: Entity, controls: move.Pad): void {
  if (!self.state.at) init(self);
  const m: move.Move = self.state.move;
  const t = touch(self, m, self.state.at);
  // Ticks in the air; a landing after fewer than 3 (spawning, a small step) is no landing.
  if (t.ground && self.state.air >= 3) engine.emit("platformer.land", { vy: m.vy });
  self.state.air = t.ground ? 0 : self.state.air + 1;
  const vx = m.vx;
  move.step(m, controls, t, self.state.platformer, engine.dt);
  if (m.did !== "") engine.emit("platformer." + m.did, { face: m.face });
  // Physics keeps MoveIntent until it is set again, and caps it at the controller's speed.
  if (m.vx !== vx) self.set("MoveIntent", { velocity: { x: m.vx, y: 0, z: 0 }, jump: false });
  self.set("CharacterState", { vertical_velocity: m.vy, grounded: t.ground });
}

export function start(self: Entity): void {
  init(self);
}

export function update(self: Entity): void {
  drive(self, pad());
}
