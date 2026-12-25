// Kit `spawners` (KIT-5): spawn a prefab on a timer, in waves or on a message, with a cap,
// and reuse the entities instead of making new ones. Import it into the script of the
// spawner entity (any entity; things appear at its position plus `at`):
//
//   import * as spawner from "../kits/spawners/spawner";   // path relative to your script
//   export function start(self: Entity) { spawner.init(self); }
//   export function onMessage(self: Entity, m: Message) { spawner.onMessage(self, m); }
//   export function update(self: Entity) { spawner.update(self); }
//
// or use `spawner_body.ts` as the whole script. The prefab file must be listed in the
// scene's `PrefabSet` resource. Parameters are the starting fields of `self.state.spawner`
// (ScriptInit); missing ones get the defaults below. All state lives there, so saves,
// replays and hashes see it.
//
// Pool: with `pool` on, a released thing is switched off (`setActive(false)`) and the next
// spawn switches it back on at the spawner, so a run of any length makes at most `cap`
// entities and the ids stop growing. A thing leaves the world by `life_seconds`, by the
// message `release` to the spawner (from the thing itself, or {id}), or by `release_all`.

export interface Spawner {
  /** Prefab file listed in the scene's `PrefabSet`. */
  prefab: string;
  /** Where things appear, from the spawner's position. */
  at: { x: number; y: number; z: number };
  /** Timed mode: seconds between spawns (0: no timer, only messages). In `wave_size` mode: between waves. */
  every_seconds: number;
  /** Things per timed spawn (1 = a steady stream; more = a wave). */
  wave_size: number;
  /** Timed spawns and waves to make in all (0 = for ever). */
  times: number;
  /** Most things alive at once; a spawn over it is skipped. Also the pool's size. */
  cap: number;
  /** Seconds a thing lives before it is released (0 = until released). */
  life_seconds: number;
  /** Reuse released things (true) or destroy them (false). */
  pool: boolean;
  /** Velocity of a thing at spawn (when it has a `RigidBody`). */
  velocity: { x: number; y: number; z: number };
  next_tick: number;
  /** Timed spawns made so far. */
  waves: number;
  /** Things spawned in all. */
  total: number;
  /** Highest scene id a spawn made (shows that ids stop growing with a pool). */
  high_id: number;
  /** Alive: scene id and the tick it is released (0 = never). */
  live: { id: number; until: number }[];
  /** Switched off and waiting for reuse. */
  free: number[];
}

export function init(self: Entity): Spawner {
  const p = self.state.spawner ?? {};
  const s: Spawner = {
    prefab: p.prefab ?? "",
    at: p.at ?? { x: 0, y: 0, z: 0 },
    every_seconds: p.every_seconds ?? 1,
    wave_size: p.wave_size ?? 1,
    times: p.times ?? 0,
    cap: p.cap ?? 10,
    life_seconds: p.life_seconds ?? 0,
    pool: p.pool ?? true,
    velocity: p.velocity ?? { x: 0, y: 0, z: 0 },
    next_tick: p.next_tick ?? Math.max(1, Math.round((p.every_seconds ?? 1) / engine.dt)),
    waves: p.waves ?? 0,
    total: p.total ?? 0,
    high_id: p.high_id ?? 0,
    live: p.live ?? [],
    free: p.free ?? [],
  };
  self.state.spawner = s;
  return s;
}

function get(self: Entity): Spawner {
  const s = self.state.spawner;
  return s && Array.isArray(s.live) && s.prefab !== undefined ? s : init(self);
}

function place(self: Entity, e: Entity, s: Spawner): void {
  const t = self.get("Transform")?.translation ?? { x: 0, y: 0, z: 0 };
  e.patch("Transform", { translation: { x: t.x + s.at.x, y: t.y + s.at.y, z: t.z + s.at.z } });
  if (e.has("RigidBody")) e.set("Velocity", { ...s.velocity });
}

/** Spawns one thing now (a pooled one if there is one). False when the cap is reached.
 *  Event `spawner.spawned` {id, reused}; message `spawned` {from} to a reused thing with a script, so its
 *  script can reset itself (a new thing gets the same in its `start` state). */
export function spawn(self: Entity): boolean {
  const s = get(self);
  // A thing the game destroyed itself leaves the list when the cap is what stops a spawn;
  // checked here, not only in the timed spawn, so a spawner driven by messages alone does
  // not stop for good (decision 0881).
  if (s.live.length >= s.cap) s.live = s.live.filter((l) => engine.entity(l.id) !== null);
  if (s.live.length >= s.cap || s.prefab === "") return false;
  let e: Entity | null = null;
  let reused = false;
  while (s.free.length > 0 && e === null) {
    e = engine.entity(s.free.pop() as number); // a destroyed pooled thing is skipped
    reused = e !== null;
  }
  if (e === null) {
    e = engine.spawnPrefab(s.prefab, { state: { spawned: { from: self.id } } });
  }
  place(self, e, s);
  if (reused) {
    e.set("MotionSnap", { count: (e.get("MotionSnap")?.count ?? 0) + 1 });
    e.setActive(true);
    if (e.has("Script")) engine.send(e, "spawned", { from: self.id });
  }
  s.live.push({ id: e.id, until: s.life_seconds > 0 ? engine.tick + Math.max(1, Math.round(s.life_seconds / engine.dt)) : 0 });
  s.total += 1;
  if (e.id > s.high_id) s.high_id = e.id;
  engine.emit("spawner.spawned", { id: e.id, reused });
  return true;
}

/** Takes `id` out of the world: switched off and kept for reuse with `pool`, else destroyed.
 *  Event `spawner.released`. */
export function release(self: Entity, id: number): boolean {
  const s = get(self);
  const i = s.live.findIndex((l) => l.id === id);
  if (i < 0) return false;
  s.live.splice(i, 1);
  const e = engine.entity(id);
  if (e !== null) {
    if (s.pool) {
      e.setActive(false);
      s.free.push(id);
    } else {
      e.destroy();
    }
  }
  engine.emit("spawner.released", { id });
  return true;
}

/** Handles messages `spawn` {n}, `wave`, `release` {id} (default: the sender), `release_all`. */
export function onMessage(self: Entity, m: Message): boolean {
  const s = get(self);
  if (m.kind === "spawn") {
    const n = m.detail && typeof m.detail.n === "number" ? m.detail.n : 1;
    for (let i = 0; i < n; i++) if (!spawn(self)) break;
    return true;
  }
  if (m.kind === "wave") {
    for (let i = 0; i < s.wave_size; i++) if (!spawn(self)) break;
    return true;
  }
  if (m.kind === "release") {
    release(self, m.detail && typeof m.detail.id === "number" ? m.detail.id : m.from);
    return true;
  }
  if (m.kind === "release_all") {
    for (const l of [...s.live]) release(self, l.id);
    return true;
  }
  return false;
}

/** Call once a tick: releases things whose life is over, then makes the timed spawn. */
export function update(self: Entity): void {
  const s = get(self);
  const now = engine.tick;
  // Backwards, so releasing (a splice) never skips an entry and no copy of the list is made.
  for (let i = s.live.length - 1; i >= 0; i--) {
    const l = s.live[i];
    if (l.until > 0 && now >= l.until) release(self, l.id);
  }
  if (s.every_seconds <= 0 || now < s.next_tick) return;
  if (s.times > 0 && s.waves >= s.times) return;
  s.next_tick = now + Math.max(1, Math.round(s.every_seconds / engine.dt));
  s.waves += 1;
  for (let i = 0; i < s.wave_size; i++) if (!spawn(self)) break;
  if (s.times > 0 && s.waves >= s.times) engine.emit("spawner.done", { total: s.total });
}
