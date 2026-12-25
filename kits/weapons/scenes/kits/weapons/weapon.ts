// Kit `weapons` (KIT-11): one weapon on the entity that holds it. Three kinds: `projectile`
// (pooled shots swept each tick, so a fast shot cannot pass through a thin wall), `ray` (an
// instant hit) and `melee` (a swing: a shape query on each tick of its active window).
// Ammunition in a magazine and a reserve, reload, knock-back and sounds. Import it into the
// holder's script:
//
//   import * as weapon from "../kits/weapons/weapon";   // path relative to your script
//   export function start(self: Entity) { weapon.init(self); }
//   export function onMessage(self: Entity, m: Message) { weapon.onMessage(self, m); }
//   export function update(self: Entity) { weapon.update(self); }
//   export function onDestroy(self: Entity) { weapon.dispose(self); }
//
// or use `weapon_body.ts` as the whole script. Fire with the message `fire` (detail `dir`:
// a world direction, optional), with `weapon.fire(self)`, or with the input action named in
// `action`. Parameters are the starting fields of `self.state.weapon` (ScriptInit); missing
// ones get the defaults below. All state lives in `self.state.weapon`, so saves, replays and
// hashes see it.
//
// A hit sends `damage {amount, knock, weapon}` to the entity hit when it has a script (the
// health and enemies kits read `amount`) and pushes a dynamic body with `ExternalImpulse`.
// Queries skip the holder, sensors, and colliders outside the `layers` mask.

type V = { x: number; y: number; z: number };

export type Kind = "projectile" | "ray" | "melee";

/** One shot in flight: the pool entity drawing it, where it is, its velocity, last tick. */
export interface Shot {
  id: number;
  p: V;
  v: V;
  until: number;
}

export interface Weapon {
  kind: Kind;
  /** Damage a hit sends and the push it gives (newton-seconds along the shot). */
  damage: number;
  knock: number;
  /** Seconds between shots or swings; with `action`, `auto` fires while it is held. */
  every: number;
  action: string;
  auto: boolean;
  reload_action: string;
  /** Aim and muzzle in the holder's own frame (its Transform rotation turns them). */
  aim: V;
  muzzle: V;
  /** Tag a target needs to be hurt ("": anything with a script); query layer mask (0: all). */
  hurts: string;
  layers: number;
  /** Magazine size (0: no ammunition), rounds in it, reserve (-1: endless), reload time. */
  mag: number;
  loaded: number;
  reserve: number;
  reload_seconds: number;
  auto_reload: boolean;
  /** Ray: range in metres. */
  range: number;
  /** Projectile: speed m/s, radius m (melee: the swing's ball), seconds it lives, downward
   *  pull m/s², pool size, look. */
  speed: number;
  radius: number;
  life: number;
  drop: number;
  pool: number;
  look: { size: number; color: { r: number; g: number; b: number } };
  /** Melee: a ball of `radius` m `reach` m ahead along the aim, live from `windup` for
   *  `active` seconds after the swing starts; each target is hit once a swing. */
  reach: number;
  windup: number;
  active: number;
  /** Sounds ("" for none): files, `builtin:` or `bank:` names. */
  sounds: { fire: string; hit: string; empty: string; reload: string };
  // Running state.
  next_shot: number;
  reload_at: number;
  swing: { at: number; hit: number[] } | null;
  free: number[];
  shots: Shot[];
}

/** Fills the missing fields of `self.state.weapon` with the defaults; spawns the pool. */
export function init(self: Entity): Weapon {
  const p = self.state.weapon ?? {};
  const kind: Kind = p.kind ?? "projectile";
  const mag = p.mag ?? (kind === "melee" ? 0 : 6);
  const w: Weapon = {
    kind,
    damage: p.damage ?? 1,
    knock: p.knock ?? 0,
    every: p.every ?? (kind === "melee" ? 0.5 : 0.25),
    action: p.action ?? "",
    auto: p.auto ?? false,
    reload_action: p.reload_action ?? "",
    aim: p.aim ?? { x: 0, y: 0, z: 1 },
    muzzle: p.muzzle ?? { x: 0, y: 0, z: 0.6 },
    hurts: p.hurts ?? "",
    layers: p.layers ?? 0,
    mag,
    loaded: p.loaded ?? mag,
    reserve: p.reserve ?? -1,
    reload_seconds: p.reload_seconds ?? 1,
    auto_reload: p.auto_reload ?? true,
    range: p.range ?? 30,
    speed: p.speed ?? 40,
    radius: p.radius ?? (kind === "melee" ? 0.5 : 0.05),
    life: p.life ?? 2,
    drop: p.drop ?? 0,
    pool: p.pool ?? 8,
    look: { size: 0.15, color: { r: 1, g: 0.85, b: 0.3 }, ...(p.look ?? {}) },
    reach: p.reach ?? 1,
    windup: p.windup ?? 0.1,
    active: p.active ?? 0.1,
    sounds: { fire: "builtin:beep", hit: "builtin:thud", empty: "", reload: "", ...(p.sounds ?? {}) },
    next_shot: p.next_shot ?? 0,
    reload_at: p.reload_at ?? 0,
    swing: p.swing ?? null,
    free: p.free ?? [],
    shots: p.shots ?? [],
  };
  // The pool: entities made once and switched on and off, never spawned per shot. They have
  // no collider, so queries never meet them.
  if (w.kind === "projectile" && w.free.length + w.shots.length === 0) {
    const s = w.look.size;
    for (let i = 0; i < w.pool; i++) {
      const e = engine.spawn(
        {
          Transform: { translation: { x: 0, y: -1000, z: 0 }, rotation: { x: 0, y: 0, z: 0, w: 1 }, scale: { x: s, y: s, z: s } },
          Model: { asset: "primitive:sphere" },
          Material: { base_color: { ...w.look.color, a: 1 }, metallic: 0, roughness: 0.5 },
          Inactive: {},
        },
        "shot",
      );
      w.free.push(e.id);
    }
  }
  self.state.weapon = w;
  return w;
}

function get(self: Entity): Weapon {
  const w = self.state.weapon;
  return w && typeof w.kind === "string" && Array.isArray(w.shots) ? w : init(self);
}

/** `v` turned by the unit quaternion `q`. */
function turn(q: { x: number; y: number; z: number; w: number }, v: V): V {
  const tx = 2 * (q.y * v.z - q.z * v.y);
  const ty = 2 * (q.z * v.x - q.x * v.z);
  const tz = 2 * (q.x * v.y - q.y * v.x);
  return {
    x: v.x + q.w * tx + (q.y * tz - q.z * ty),
    y: v.y + q.w * ty + (q.z * tx - q.x * tz),
    z: v.z + q.w * tz + (q.x * ty - q.y * tx),
  };
}

function unit(v: V): V | null {
  const l = Math.sqrt(v.x * v.x + v.y * v.y + v.z * v.z);
  return l > 1e-6 ? { x: v.x / l, y: v.y / l, z: v.z / l } : null;
}

function ticks(seconds: number): number {
  return Math.max(1, Math.round(seconds / engine.dt));
}

function sound(name: string, at: V): void {
  if (name !== "") engine.playSound(name, { at });
}

/** Muzzle and aim in the world, from the holder's Transform; `dir` (world) replaces the aim. */
function frame(self: Entity, w: Weapon, dir?: V): { at: V; dir: V } | null {
  const t = self.get("Transform");
  if (!t) return null;
  const q = t.rotation;
  const m = turn(q, w.muzzle);
  const d = unit(dir ?? turn(q, w.aim));
  if (!d) return null;
  return { at: { x: t.translation.x + m.x, y: t.translation.y + m.y, z: t.translation.z + m.z }, dir: d };
}

function opts(self: Entity, w: Weapon): QueryOptions {
  return { exclude: self, skipSensors: true, layers: w.layers };
}

/** What a hit does: damage to a scripted target that carries `hurts`, a push to a dynamic
 *  body, events and the hit sound. */
function strike(self: Entity, w: Weapon, target: Entity, point: V, dir: V): void {
  engine.emit("weapon.impact", { target: target.id, kind: w.kind });
  sound(w.sounds.hit, point);
  const k = { x: dir.x * w.knock, y: dir.y * w.knock, z: dir.z * w.knock };
  if (w.knock > 0 && target.get("RigidBody")?.kind === "Dynamic") {
    const now = target.get("ExternalImpulse");
    const l = now ? now.linear : { x: 0, y: 0, z: 0 };
    target.set("ExternalImpulse", {
      linear: { x: l.x + k.x, y: l.y + k.y, z: l.z + k.z },
      angular: now ? now.angular : { x: 0, y: 0, z: 0 },
    });
  }
  if (!target.has("Script") || (w.hurts !== "" && !target.hasTag(w.hurts))) return;
  engine.send(target, "damage", { amount: w.damage, knock: k, weapon: self.id });
  engine.emit("weapon.hit", { target: target.id, kind: w.kind, amount: w.damage });
}

/** Removes the shot pool, shots in flight too. Call it from the holder's `onDestroy`: the
 *  pool's entities are separate, so they would outlive the holder. */
export function dispose(self: Entity): void {
  const w = self.state.weapon as Weapon | undefined;
  if (!w) return;
  for (const id of w.free) engine.destroy(id);
  for (const s of w.shots) engine.destroy(s.id);
  w.free = [];
  w.shots = [];
}

/** Starts a reload when it can. True when one started. */
export function reload(self: Entity): boolean {
  const w = get(self);
  if (w.mag <= 0 || w.reload_at > 0 || w.loaded >= w.mag || w.reserve === 0) return false;
  w.reload_at = engine.tick + ticks(w.reload_seconds);
  engine.emit("weapon.reload", { loaded: w.loaded, reserve: w.reserve });
  const t = self.get("Transform");
  if (t) sound(w.sounds.reload, t.translation);
  return true;
}

/** Fires once if it is ready (not between shots, not reloading, a round loaded); `dir` is a
 *  world direction that replaces the aim. True when it fired. */
export function fire(self: Entity, dir?: V): boolean {
  const w = get(self);
  const tick = engine.tick;
  if (tick < w.next_shot || w.reload_at > 0) return false;
  const f = frame(self, w, dir);
  if (!f) return false;
  w.next_shot = tick + ticks(w.every);
  if (w.mag > 0 && w.loaded <= 0) {
    engine.emit("weapon.empty", {});
    sound(w.sounds.empty, f.at);
    if (w.auto_reload) reload(self);
    return false;
  }
  if (w.mag > 0) w.loaded -= 1;
  engine.emit("weapon.fired", { kind: w.kind, loaded: w.loaded });
  sound(w.sounds.fire, f.at);
  if (w.kind === "ray") {
    const hit = engine.raycast(f.at, f.dir, w.range, self);
    if (hit) strike(self, w, hit.entity, hit.point, f.dir);
  } else if (w.kind === "melee") {
    w.swing = { at: tick, hit: [] };
  } else {
    // A free pool entity, else the oldest shot in flight is taken back.
    let id = w.free.pop();
    if (id === undefined) {
      const old = w.shots.shift();
      if (!old) return true;
      id = old.id;
    }
    w.shots.push({
      id,
      p: f.at,
      v: { x: f.dir.x * w.speed, y: f.dir.y * w.speed, z: f.dir.z * w.speed },
      until: tick + ticks(w.life),
    });
    engine.entity(id)?.setActive(true);
  }
  return true;
}

/** Handles messages `fire {dir?}`, `reload` and `ammo {amount}` (adds to the reserve).
 *  True when the message was the weapon's. */
export function onMessage(self: Entity, m: Message): boolean {
  if (m.kind === "fire") {
    const d = m.detail && m.detail.dir;
    fire(self, d && typeof d.x === "number" ? d : undefined);
    return true;
  }
  if (m.kind === "reload") {
    reload(self);
    return true;
  }
  if (m.kind === "ammo") {
    const w = get(self);
    const n = m.detail && typeof m.detail.amount === "number" ? m.detail.amount : 1;
    if (w.reserve >= 0) w.reserve += n;
    engine.emit("weapon.ammo", { reserve: w.reserve });
    return true;
  }
  return false;
}

/** Moves every shot one tick along a swept ball: the first collider on the way stops it. */
function fly(self: Entity, w: Weapon): void {
  const dt = engine.dt;
  const keep: Shot[] = [];
  for (const s of w.shots) {
    s.v.y -= w.drop * dt;
    const speed = Math.sqrt(s.v.x * s.v.x + s.v.y * s.v.y + s.v.z * s.v.z);
    const dir = unit(s.v);
    const step = speed * dt;
    const hit = dir
      ? w.radius > 0
        ? engine.shapeCast({ Ball: { radius: w.radius } }, s.p, dir, step, opts(self, w))
        : engine.raycastAll(s.p, dir, step, opts(self, w))[0] ?? null
      : null;
    const e = engine.entity(s.id);
    if (hit && dir) {
      strike(self, w, hit.entity, hit.point, dir);
    } else if (engine.tick < s.until) {
      s.p = { x: s.p.x + s.v.x * dt, y: s.p.y + s.v.y * dt, z: s.p.z + s.v.z * dt };
      e?.patch("Transform", { translation: s.p });
      keep.push(s);
      continue;
    }
    e?.setActive(false);
    w.free.push(s.id);
  }
  w.shots = keep;
}

/** The live ticks of a swing: every target the ball touches is struck once. */
function swing(self: Entity, w: Weapon): void {
  const sw = w.swing;
  if (!sw) return;
  const from = sw.at + Math.round(w.windup / engine.dt);
  const to = from + ticks(w.active);
  if (engine.tick < from) return;
  if (engine.tick >= to) {
    w.swing = null;
    return;
  }
  const f = frame(self, w);
  if (!f) return;
  const at = { x: f.at.x + f.dir.x * w.reach, y: f.at.y + f.dir.y * w.reach, z: f.at.z + f.dir.z * w.reach };
  for (const t of engine.overlap({ Ball: { radius: w.radius } }, at, opts(self, w))) {
    if (sw.hit.includes(t.id)) continue;
    sw.hit.push(t.id);
    strike(self, w, t, at, f.dir);
  }
}

/** Call once a tick: input, reload, shots in flight, the swing. */
export function update(self: Entity): void {
  const w = get(self);
  if (w.action !== "" && (w.auto ? engine.pressed(w.action) : engine.justPressed(w.action))) fire(self);
  if (w.reload_action !== "" && engine.justPressed(w.reload_action)) reload(self);
  if (w.reload_at > 0 && engine.tick >= w.reload_at) {
    const n = w.reserve < 0 ? w.mag - w.loaded : Math.min(w.mag - w.loaded, w.reserve);
    w.loaded += n;
    if (w.reserve > 0) w.reserve -= n;
    w.reload_at = 0;
    engine.emit("weapon.reloaded", { loaded: w.loaded, reserve: w.reserve });
  }
  if (w.shots.length > 0) fly(self, w);
  if (w.swing) swing(self, w);
}
