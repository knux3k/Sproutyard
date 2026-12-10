// Kit `mechanisms`: a door, lift or platform that moves its entity by `offset` from where it
// starts, along an easing curve, taking `seconds`. Put it on an entity with a kinematic
// `RigidBody`, a `Collider` and the tag `mech` (a character with `ride_platforms` is carried).
//   follow  goes to the far place while `channel` is on and back while it is off, turning round
//           in the middle if the level changes (a door, a lift).
//   patrol  goes there and back for as long as `channel` is on (always when it is ""), waiting
//           `wait` seconds at each end.
// Parameters in `self.state.mover`: `channel` ("door"), `offset` ({x:0, y:3, z:0}), `seconds`
// (2), `ease` ("QuadInOut"), `mode` ("follow"), `wait` (0). Events `mover.start` {to: "far" |
// "home"} and `mover.arrived` {at: "far" | "home"}.
import { signal } from "./mech";

interface Mover {
  channel: string;
  offset: { x: number; y: number; z: number };
  seconds: number;
  ease: Easing;
  mode: string;
  wait: number;
  /** Where the entity started. */
  home: { x: number; y: number; z: number };
  /** 0 at home, 1 at the far place. */
  p: number;
  /** 1 toward the far place, -1 toward home, 0 at rest. */
  dir: number;
  /** The level of `channel`. */
  on: boolean;
  /** Seconds left of a wait at an end. */
  w: number;
}

function params(self: Entity): Mover {
  const p = self.state.mover ?? {};
  if (p.p === undefined) {
    const t = self.get("Transform")?.translation ?? { x: 0, y: 0, z: 0 };
    self.state.mover = {
      channel: p.channel ?? "door",
      offset: p.offset ?? { x: 0, y: 3, z: 0 },
      seconds: p.seconds ?? 2,
      ease: p.ease ?? "QuadInOut",
      mode: p.mode ?? "follow",
      wait: p.wait ?? 0,
      home: { x: t.x, y: t.y, z: t.z },
      p: 0,
      dir: 0,
      on: false,
      w: 0,
    };
  }
  return self.state.mover;
}

export function start(self: Entity): void {
  const m = params(self);
  if (m.mode === "patrol" && m.channel === "") m.dir = 1;
}

export function onMessage(self: Entity, msg: Message): void {
  const s = signal(msg);
  const m = params(self);
  if (!s || s.channel !== m.channel || s.on === m.on) return;
  m.on = s.on;
  if (m.mode === "patrol") {
    if (s.on && m.dir === 0) m.dir = m.p >= 1 ? -1 : 1;
    return;
  }
  if (s.on ? m.p >= 1 : m.p <= 0) return;
  m.dir = s.on ? 1 : -1;
  engine.emit("mover.start", { to: s.on ? "far" : "home" });
}

export function update(self: Entity): void {
  const m = params(self);
  if (m.dir === 0) return;
  if (m.mode === "patrol" && m.channel !== "" && !m.on) return;
  if (m.w > 0) {
    m.w = Math.max(0, m.w - engine.dt);
    return;
  }
  m.p = Math.min(1, Math.max(0, m.p + (m.dir * engine.dt) / m.seconds));
  const e = engine.ease(m.ease, m.p);
  const t = self.get("Transform");
  if (!t) return;
  t.translation.x = m.home.x + m.offset.x * e;
  t.translation.y = m.home.y + m.offset.y * e;
  t.translation.z = m.home.z + m.offset.z * e;
  self.set("Transform", t);
  if (m.p < 1 && m.p > 0) return;
  const at = m.p >= 1 ? "far" : "home";
  engine.emit("mover.arrived", { at });
  if (m.mode === "patrol") {
    m.dir = -m.dir;
    m.w = m.wait;
  } else {
    m.dir = 0;
  }
}
