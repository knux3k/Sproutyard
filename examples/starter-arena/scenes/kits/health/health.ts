// Kit `health` (KIT-1): hit points, damage with a short safe time after a hit, healing,
// death and an optional health bar. Import it into an entity's own script:
//
//   import * as health from "../kits/health/health";   // path relative to your script
//   export function start(self: Entity) { health.init(self); }
//   export function onMessage(self: Entity, m: Message) {
//     if (health.onMessage(self, m)) return;
//     if (m.kind === "died") { /* game over, respawn, drop loot ... */ }
//   }
//
// or use `health_body.ts` as the whole script. Parameters are the starting fields of
// `self.state.health`, set in the entity's `ScriptInit` (starting state, read by the first
// turn); missing ones get the defaults below. All state lives in `self.state.health`, so saves, replays and hashes see it.

export interface Health {
  /** Hit points when full. */
  max: number;
  hp: number;
  /** Seconds after a hit during which further damage is ignored. */
  safe_seconds: number;
  /** First tick at which damage counts again. */
  safe_until: number;
  dead: boolean;
  /** Width of a full bar (Transform scale x of children tagged `health_bar`). */
  bar_width: number;
}

/** Fills the missing fields of `self.state.health` with the defaults and draws the bar. */
export function init(self: Entity): Health {
  const p = self.state.health ?? {};
  const max = p.max ?? 3;
  const h: Health = {
    max,
    hp: p.hp ?? max,
    safe_seconds: p.safe_seconds ?? 0.5,
    safe_until: p.safe_until ?? 0,
    dead: p.dead ?? false,
    bar_width: p.bar_width ?? 1,
  };
  self.state.health = h;
  showBar(self, h);
  return h;
}

function get(self: Entity): Health {
  const h = self.state.health;
  return h && typeof h.dead === "boolean" ? h : init(self);
}

/** Takes `amount` hit points unless dead or inside the safe time. On reaching 0: events
 *  `health.died`, and message `died` {from} to `self` (next turn). True if it counted. */
export function damage(self: Entity, amount: number, from = 0): boolean {
  const h = get(self);
  if (h.dead || !(amount > 0) || engine.tick < h.safe_until) return false;
  h.hp = Math.max(0, h.hp - amount);
  h.safe_until = engine.tick + Math.max(1, Math.round(h.safe_seconds / engine.dt));
  engine.emit("health.hurt", { hp: h.hp, amount, from });
  if (h.hp === 0) {
    h.dead = true;
    engine.emit("health.died", { from });
    engine.send(self, "died", { from });
  }
  showBar(self, h);
  return true;
}

/** Gives back up to `amount` hit points (never above `max`, never to the dead). */
export function heal(self: Entity, amount: number): boolean {
  const h = get(self);
  if (h.dead || !(amount > 0) || h.hp >= h.max) return false;
  h.hp = Math.min(h.max, h.hp + amount);
  engine.emit("health.healed", { hp: h.hp, amount });
  showBar(self, h);
  return true;
}

/** Full hit points, alive again, no safe time (for respawning). */
export function revive(self: Entity): void {
  const h = get(self);
  h.hp = h.max;
  h.dead = false;
  h.safe_until = 0;
  showBar(self, h);
}

/** Handles messages `damage` {amount} and `heal` {amount}. True when the message was one. */
export function onMessage(self: Entity, m: Message): boolean {
  const amount = m.detail && typeof m.detail.amount === "number" ? m.detail.amount : 1;
  if (m.kind === "damage") {
    damage(self, amount, m.from);
    return true;
  }
  if (m.kind === "heal") {
    heal(self, amount);
    return true;
  }
  return false;
}

/** Hit points of any entity using this kit (read-only copy for others), or -1. */
export function hpOf(e: Entity): number {
  const h = e.state.health;
  return h && typeof h.hp === "number" ? h.hp : -1;
}

/** Asks `target` to take damage: what a bullet, a trap or an enemy calls. */
export function hurt(target: Entity | number, amount = 1): void {
  engine.send(target, "damage", { amount });
}

function showBar(self: Entity, h: Health): void {
  for (const c of self.children) {
    if (!c.hasTag("health_bar")) continue;
    const t = c.get("ChildOf");
    if (!t) continue;
    const x = h.max > 0 ? (h.bar_width * h.hp) / h.max : 0;
    if (t.scale.x !== x) c.patch("ChildOf", { scale: { x } });
  }
}
