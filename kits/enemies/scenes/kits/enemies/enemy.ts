// Kit `enemies` (KIT-10): a small state machine and ready behaviours for things that walk
// about and hurt the player: patrol points, see and chase, keep distance and shoot, flee when
// hurt, give up and return. Import it into the enemy's own script:
//
//   import * as enemy from "../kits/enemies/enemy";   // path relative to your script
//   export function start(self: Entity) { enemy.init(self); }
//   export function onMessage(self: Entity, m: Message) { enemy.onMessage(self, m); }
//   export function update(self: Entity) { enemy.update(self); }
//
// or use `enemy_body.ts` as the whole script. The entity needs a `NavAgent` (walks to its
// `goal` over a `NavArea`); the kit only sets that goal. Parameters are the starting fields
// of `self.state.enemy` (ScriptInit); missing ones get the defaults below. All state lives in
// `self.state.enemy`, so saves, replays and hashes see it.
//
// States: patrol -> (sees target) chase or shoot -> (lost it for `lose_seconds`) return ->
// (home) patrol. Hurt below `flee_below` of full hit points: flee for `flee_seconds`, then
// return. Sight needs range, a view cone and a clear `engine.raycast`; it is checked every
// `think_every` ticks, shifted by the entity id so 200 enemies do not all look on one tick.

export type State = "patrol" | "chase" | "shoot" | "flee" | "return" | "dead";

export interface Enemy {
  /** What it does on seeing the target: "chase" (touch damage) or "shoot" (keep distance). */
  behaviour: "chase" | "shoot";
  /** Tag of the entities to see and hurt. */
  target: string;
  /** Sight range in metres, view cone in degrees, eye height above the origin (the ray goes
  *  from there to the target's origin). */
  sight: number;
  fov: number;
  eye: number;
  /** Ticks between looks. */
  think_every: number;
  /** Seconds without sight before giving up. */
  lose_seconds: number;
  /** Patrol points (x, z) and seconds to wait at each. Empty: stands at home. */
  points: Array<{ x: number; z: number }>;
  wait_seconds: number;
  /** Chase: contact damage within `range` metres, `every` seconds. */
  touch: { range: number; damage: number; every: number };
  /** Shoot: stay `min`..`max` metres away, fire within `range`, `every` seconds, `damage`. */
  keep: { min: number; max: number };
  shoot: { range: number; damage: number; every: number };
  /** Own hit points (messages `damage`, `heal`); 0 leaves them to the health kit. */
  hp: number;
  max: number;
  /** Flee at or below this fraction of full hit points (0: never) for `flee_seconds`. */
  flee_below: number;
  flee_seconds: number;
  flee_distance: number;
  state: State;
  /** Tick the state began. */
  since: number;
  /** Where it started, where it was last seen, the tick of that, next patrol point, goal set. */
  home: { x: number; z: number };
  seen: { x: number; z: number; tick: number } | null;
  idx: number;
  wait_until: number;
  next_attack: number;
  /** Direction it faces (unit, x and z). */
  face: { x: number; z: number };
  goal: { x: number; z: number } | null;
}

// Ticks between thinking turns, by entity id, so a turn off the beat returns before it reads
// `self.state` (the engine then skips that state's parse and stringify). Only a copy of
// `think_every`, refreshed whenever the state is read: a loaded save starts it empty and the
// turns come out the same.
const beat = new Map<number, number>();

/** Fills the missing fields of `self.state.enemy` with the defaults. */
export function init(self: Entity): Enemy {
  const p = self.state.enemy ?? {};
  const t = self.get("Transform")?.translation ?? { x: 0, y: 0, z: 0 };
  const e: Enemy = {
    behaviour: p.behaviour ?? "chase",
    target: p.target ?? "player",
    sight: p.sight ?? 8,
    fov: p.fov ?? 120,
    eye: p.eye ?? 0.5,
    think_every: p.think_every ?? 5,
    lose_seconds: p.lose_seconds ?? 3,
    points: p.points ?? [],
    wait_seconds: p.wait_seconds ?? 1,
    touch: { range: 1.5, damage: 1, every: 1, ...(p.touch ?? {}) },
    keep: { min: 4, max: 6, ...(p.keep ?? {}) },
    shoot: { range: 7, damage: 1, every: 1, ...(p.shoot ?? {}) },
    hp: p.hp ?? 3,
    max: p.max ?? p.hp ?? 3,
    flee_below: p.flee_below ?? 0,
    flee_seconds: p.flee_seconds ?? 4,
    flee_distance: p.flee_distance ?? 6,
    state: p.state ?? "patrol",
    since: p.since ?? 0,
    home: p.home ?? { x: t.x, z: t.z },
    seen: p.seen ?? null,
    idx: p.idx ?? 0,
    wait_until: p.wait_until ?? 0,
    next_attack: p.next_attack ?? 0,
    face: p.face ?? { x: 0, z: 1 },
    goal: p.goal ?? null,
  };
  self.state.enemy = e;
  beat.set(self.id, Math.max(1, e.think_every));
  return e;
}

function get(self: Entity): Enemy {
  const e = self.state.enemy;
  if (!(e && typeof e.state === "string" && e.home)) return init(self);
  beat.set(self.id, Math.max(1, e.think_every));
  return e;
}

function enter(self: Entity, e: Enemy, to: State): void {
  if (e.state === to) return;
  engine.emit("enemy.state", { from: e.state, to });
  e.state = to;
  e.since = engine.tick;
}

/** Walks to (x, z) by moving the NavAgent's goal; a goal less than a quarter metre from the
 *  last one is left alone so the route is not planned again every look. */
function walkTo(self: Entity, e: Enemy, x: number, z: number): void {
  if (e.goal && Math.abs(e.goal.x - x) < 0.25 && Math.abs(e.goal.z - z) < 0.25) return;
  e.goal = { x, z };
  const g = self.get("NavAgent")?.goal;
  self.patch("NavAgent", { goal: { x, y: g ? g.y : 0, z } });
}

/** Fraction of full hit points left: own, else the health kit's, else 1. */
export function fraction(self: Entity): number {
  const e = get(self);
  if (e.hp > 0 || e.max > 0) return e.max > 0 ? e.hp / e.max : 1;
  const h = self.state.health;
  return h && h.max > 0 ? h.hp / h.max : 1;
}

/** The nearest living entity with the target tag in sight, or null. Costs one ray. */
export function look(self: Entity): Entity | null {
  const e = get(self);
  const me = self.get("Transform")?.translation;
  if (!me) return null;
  let best: Entity | null = null;
  let bestD = e.sight * e.sight + 1;
  const cos = Math.cos((e.fov * Math.PI) / 360);
  for (const t of engine.tagged(e.target)) {
    if (t.id === self.id || t.state.dead === true || t.state.health?.dead === true) continue;
    const p = t.get("Transform")?.translation;
    if (!p) continue;
    const dx = p.x - me.x;
    const dz = p.z - me.z;
    const d2 = dx * dx + dz * dz;
    if (d2 >= bestD) continue;
    const d = Math.sqrt(d2);
    // Right next to it counts as seen: a ray starting inside a collider hits nothing.
    if (d <= 0.9 * e.touch.range) {
      best = t;
      bestD = d2;
      continue;
    }
    // Inside the view cone.
    if ((dx * e.face.x + dz * e.face.z) / d < cos) continue;
    const dy = p.y - (me.y + e.eye);
    const len = Math.sqrt(d2 + dy * dy);
    const hit = engine.raycast(
      { x: me.x, y: me.y + e.eye, z: me.z },
      { x: dx / len, y: dy / len, z: dz / len },
      len + 0.05,
      self,
    );
    if (hit && hit.entity.id === t.id) {
      best = t;
      bestD = d2;
    }
  }
  return best;
}

function attack(self: Entity, e: Enemy, target: Entity, amount: number, every: number, kind: string): void {
  if (engine.tick < e.next_attack) return;
  e.next_attack = engine.tick + Math.max(1, Math.round(every / engine.dt));
  engine.send(target, "damage", { amount });
  engine.emit(kind, { target: target.id, amount });
}

/** Handles messages `damage` {amount} and `heal` {amount} for own hit points. Reaching 0:
 *  event `enemy.died`, state `dead`, the agent stops, and message `died` to itself. */
export function onMessage(self: Entity, m: Message): boolean {
  const e = get(self);
  if ((m.kind !== "damage" && m.kind !== "heal") || e.max <= 0) return false;
  const amount = m.detail && typeof m.detail.amount === "number" ? m.detail.amount : 1;
  if (e.state === "dead") return true;
  if (m.kind === "heal") {
    e.hp = Math.min(e.max, e.hp + amount);
    return true;
  }
  e.hp = Math.max(0, e.hp - amount);
  engine.emit("enemy.hurt", { hp: e.hp, from: m.from });
  if (e.hp === 0) {
    enter(self, e, "dead");
    self.patch("NavAgent", { active: false });
    engine.emit("enemy.died", { from: m.from });
    engine.send(self, "died", { from: m.from });
  }
  return true;
}

/** Call once a tick. */
export function update(self: Entity): void {
  // A thinking turn every `think_every` ticks, shifted by the id: 200 enemies cost a fifth.
  // Off the beat it returns without touching the state, so the turn costs next to nothing.
  const known = beat.get(self.id);
  if (known !== undefined && (engine.tick + self.id) % known !== 0) return;
  const e = get(self);
  if (e.state === "dead") return;
  const every = Math.max(1, e.think_every);
  if ((engine.tick + self.id) % every !== 0) return;
  const me = self.get("Transform")?.translation;
  if (!me) return;
  const tick = engine.tick;
  const dt = engine.dt;

  // Face the way it walks.
  const v = self.get("NavAgentState")?.velocity;
  if (v && v.x * v.x + v.z * v.z > 0.04) {
    const l = Math.sqrt(v.x * v.x + v.z * v.z);
    e.face = { x: v.x / l, z: v.z / l };
  }

  const target = look(self);
  if (target) {
    const p = target.get("Transform")!.translation;
    e.seen = { x: p.x, z: p.z, tick };
  }
  const sees = target !== null;
  const lost = e.seen === null || tick - e.seen.tick > Math.round(e.lose_seconds / dt);

  if (e.flee_below > 0 && e.state !== "flee" && e.seen && fraction(self) <= e.flee_below && !lost) {
    enter(self, e, "flee");
    const dx = me.x - e.seen.x;
    const dz = me.z - e.seen.z;
    const l = Math.max(0.01, Math.sqrt(dx * dx + dz * dz));
    walkTo(self, e, me.x + (dx / l) * e.flee_distance, me.z + (dz / l) * e.flee_distance);
  }

  switch (e.state) {
    case "patrol": {
      if (sees) {
        enter(self, e, e.behaviour);
        break;
      }
      if (e.points.length === 0) {
        walkTo(self, e, e.home.x, e.home.z);
        break;
      }
      const p = e.points[e.idx % e.points.length];
      walkTo(self, e, p.x, p.z);
      const dx = p.x - me.x;
      const dz = p.z - me.z;
      if (dx * dx + dz * dz < 0.25) {
        if (e.wait_until === 0) {
          e.wait_until = tick + Math.max(1, Math.round(e.wait_seconds / dt));
        } else if (tick >= e.wait_until) {
          e.idx = (e.idx + 1) % e.points.length;
          e.wait_until = 0;
          engine.emit("enemy.patrol_point", { index: e.idx });
        }
      }
      break;
    }
    case "chase": {
      if (lost) {
        enter(self, e, "return");
        break;
      }
      if (e.seen) walkTo(self, e, e.seen.x, e.seen.z);
      if (target) {
        const p = target.get("Transform")!.translation;
        const dx = p.x - me.x;
        const dz = p.z - me.z;
        if (dx * dx + dz * dz <= e.touch.range * e.touch.range)
          attack(self, e, target, e.touch.damage, e.touch.every, "enemy.touch");
      }
      break;
    }
    case "shoot": {
      if (lost) {
        enter(self, e, "return");
        break;
      }
      if (!e.seen) break;
      const dx = e.seen.x - me.x;
      const dz = e.seen.z - me.z;
      const d = Math.max(0.01, Math.sqrt(dx * dx + dz * dz));
      if (d > e.keep.max) walkTo(self, e, e.seen.x, e.seen.z);
      else if (d < e.keep.min) walkTo(self, e, me.x - (dx / d) * 2, me.z - (dz / d) * 2);
      else walkTo(self, e, me.x, me.z);
      e.face = { x: dx / d, z: dz / d };
      // The ray of the look says the way is clear: fire on the tick it saw the target.
      if (target && d <= e.shoot.range) attack(self, e, target, e.shoot.damage, e.shoot.every, "enemy.shot");
      break;
    }
    case "flee": {
      if (tick - e.since >= Math.round(e.flee_seconds / dt)) enter(self, e, "return");
      break;
    }
    case "return": {
      if (sees) {
        enter(self, e, e.behaviour);
        break;
      }
      const to = e.points.length > 0 ? e.points[e.idx % e.points.length] : e.home;
      walkTo(self, e, to.x, to.z);
      const dx = to.x - me.x;
      const dz = to.z - me.z;
      if (dx * dx + dz * dz < 0.25) {
        e.seen = null;
        enter(self, e, "patrol");
      }
      break;
    }
  }
}
