// Kit `effects` (KIT-15): the whole script on the root of every effect prefab. A game plays an
// effect by spawning its prefab (`engine.spawnPrefab("kits/effects/dust.prefab.json", { at })`);
// a copy that stays (`keep`) plays again on the message `effect.play`.
//
// The prefab's children are its parts: particle emitters, switched off in the file so nothing
// shows before the first play. In the file a part's `ParticleBursts` are the bursts of one
// play, each `tick` a delay in ticks after the play. A play turns the parts on, starts those
// bursts from the current tick and emits `effect.played`; the root's `SoundCues` play the
// prefab's sound on that event. Without `keep` the copy removes itself once the last particle
// is gone. Everything is in `self.state.effect` and the components, so saves, replays and
// hashes see it.
//
// A part with a `rate` above 0 and no `ParticleBursts` is a stream (fire, rain, snow): a play
// turns it on and it runs until the message `effect.stop`. Streams thicken in and thin out over
// `fade` seconds through `ParticleDensity`, which adds and removes particles without moving the
// ones in the air, so nothing pops; `effect.stopped` is emitted when a stop begins. A stream
// effect without `keep` removes itself once it has thinned out (or after `life` seconds when the
// starting state gives one: a stop at `life - fade`).
//
// Parameters (all optional, the root's starting state):
// `{ effect: { count, keep, play, life, fade } }`.

export interface Burst {
  tick: number;
  count: number;
  offset: Vec3;
}

export interface Part {
  id: number;
  /** One play's bursts, as the prefab file gives them (delays in ticks). */
  bursts: Burst[];
  /** Ticks a particle of this part lives. */
  life: number;
  /** Runs while the effect is on (`rate` above 0, no bursts in the file). */
  stream: boolean;
}

export interface Effect {
  /** The root's name when it started: the effect in `effect.played`. */
  name: string;
  /** Multiplies every burst's particle count (1 = as tuned). */
  count: number;
  /** Stays after a play, for `effect.play`; otherwise removed after `life` seconds (with
   *  streams, once thinned out after a stop). */
  keep: boolean;
  /** Seconds from a play to the removal (default: until the last particle is gone; with
   *  streams: 0, until `effect.stop`). */
  life: number;
  plays: number;
  parts: Part[];
  /** Seconds a stream takes to thicken in and to thin out. */
  fade: number;
  /** Streams: on, and thinning out after a stop. */
  running: boolean;
  stopping: boolean;
  /** Streams: the tick the share rises from, the tick it falls from once stopping and the
   *  tick of a timed stop from `life` (-1: none). `on` and `off` are shifted so a share never
   *  jumps when a play or a stop comes mid-fade (either may be before tick 0). */
  on: number;
  off: number;
  until: number;
}

/** The renderer draws only the newest 32 bursts of an emitter (`MAX_BURSTS`). */
const MAX_BURSTS = 32;

export function start(self: Entity): void {
  const p = self.state.effect ?? {};
  const parts: Part[] = [];
  let ticks = 0;
  let streams = false;
  for (const c of self.children) {
    const b = c.get("ParticleBursts");
    const em = c.get("ParticleEmitter");
    if (!em) continue;
    const stream = !b && em.rate > 0;
    if (!b && !stream) continue;
    const trail = c.get("ParticleTrail");
    const life = Math.ceil((em.lifetime + (trail ? trail.seconds : 0)) / engine.dt);
    parts.push({ id: c.id, bursts: b ? b.bursts : [], life, stream });
    if (stream) {
      streams = true;
      c.set("ParticleDensity", { share: 0 });
    } else {
      for (const x of b.bursts) ticks = Math.max(ticks, x.tick + life);
      c.set("ParticleBursts", { bursts: [] });
    }
  }
  const e: Effect = {
    name: self.name ?? "",
    count: p.count ?? 1,
    keep: p.keep ?? false,
    // A stream runs until it is stopped: 0 here means no timed stop.
    life: p.life ?? (streams ? 0 : ticks * engine.dt),
    plays: 0,
    parts,
    fade: p.fade ?? 1,
    running: false,
    stopping: false,
    on: 0,
    off: 0,
    until: -1,
  };
  self.state.effect = e;
  if (p.play ?? true) play(self);
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "effect.play") play(self);
  else if (m.kind === "effect.stop") stop(self);
}

/** Moves each stream's share toward on or off; written only while it changes. */
export function update(self: Entity): void {
  const e: Effect = self.state.effect;
  if (!e.running) return;
  const now = engine.tick;
  if (!e.stopping && e.until >= 0 && now >= e.until) stop(self);
  const share = streamShare(e, now);
  for (const part of e.parts) {
    if (!part.stream) continue;
    const c = engine.entity(part.id);
    if (!c) continue;
    // `count` thins a stream (below 1); a stream is never drawn thicker than tuned.
    const want = share * Math.min(1, e.count);
    const d = c.get("ParticleDensity");
    if (!d || d.share !== want) c.set("ParticleDensity", { share: want });
  }
  if (!e.stopping || share > 0) return;
  // Thinned out: the streams are switched off and a copy that is not kept goes.
  for (const part of e.parts) {
    const c = part.stream ? engine.entity(part.id) : undefined;
    if (c && c.active) c.setActive(false);
  }
  e.running = false;
  e.stopping = false;
  self.state.effect = e;
  if (!e.keep) engine.destroy(self);
}

/** Ticks of a stream's fade (at least one). */
function fadeTicks(e: Effect): number {
  return Math.max(1, Math.round(e.fade / engine.dt));
}

/** The streams' share at `now` (0 to 1): rising from `on`, falling from `off` once stopping. */
function streamShare(e: Effect, now: number): number {
  const up = Math.min(1, (now - e.on) / fadeTicks(e));
  if (!e.stopping) return up;
  return Math.max(0, Math.min(up, 1 - (now - e.off) / fadeTicks(e)));
}

/** Starts thinning the streams out, from the share they have reached. */
export function stop(self: Entity): void {
  const e: Effect = self.state.effect;
  if (!e.running || e.stopping) return;
  const now = engine.tick;
  // `off` is placed so the falling share starts at the share reached: no jump.
  e.off = now - Math.round((1 - streamShare(e, now)) * fadeTicks(e));
  e.stopping = true;
  e.until = -1;
  self.state.effect = e;
  engine.emit("effect.stopped", { effect: e.name, plays: e.plays });
}

/** Starts one play now: bursts, parts on, the event (and with it the sound). */
export function play(self: Entity): void {
  const e: Effect = self.state.effect;
  const now = engine.tick;
  let streams = false;
  for (const part of e.parts) {
    const c = engine.entity(part.id);
    if (!c) continue;
    if (part.stream) {
      streams = true;
      if (!c.active) c.setActive(true);
      continue;
    }
    const old = c.get("ParticleBursts");
    // Bursts whose particles are all gone are dropped, so a kept effect stays small.
    const live = (old ? old.bursts : []).filter((b) => b.tick + part.life > now);
    for (const b of part.bursts) {
      const count = Math.max(1, Math.round(b.count * e.count));
      live.push({ tick: now + b.tick, count, offset: b.offset });
    }
    c.set("ParticleBursts", { bursts: live.slice(-MAX_BURSTS) });
    if (!c.active) c.setActive(true);
  }
  if (streams) {
    // A play while on keeps the share; while thinning out it thickens again from there.
    if (!e.running) e.on = now;
    else if (e.stopping) e.on = now - Math.round(streamShare(e, now) * fadeTicks(e));
    e.running = true;
    e.stopping = false;
    e.until = e.life > 0 ? now + Math.max(0, Math.round(e.life / engine.dt) - fadeTicks(e)) : -1;
  }
  e.plays += 1;
  self.state.effect = e;
  engine.emit("effect.played", { effect: e.name, plays: e.plays });
  if (!e.keep && !streams) engine.destroy(self, e.life);
}
