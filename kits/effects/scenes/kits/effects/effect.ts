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
// Parameters (all optional, the root's starting state): `{ effect: { count, keep, play, life } }`.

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
}

export interface Effect {
  /** The root's name when it started: the effect in `effect.played`. */
  name: string;
  /** Multiplies every burst's particle count (1 = as tuned). */
  count: number;
  /** Stays after a play, for `effect.play`; otherwise removed after `life` seconds. */
  keep: boolean;
  /** Seconds from a play to the removal (default: until the last particle is gone). */
  life: number;
  plays: number;
  parts: Part[];
}

/** The renderer draws only the newest 32 bursts of an emitter (`MAX_BURSTS`). */
const MAX_BURSTS = 32;

export function start(self: Entity): void {
  const p = self.state.effect ?? {};
  const parts: Part[] = [];
  let ticks = 0;
  for (const c of self.children) {
    const b = c.get("ParticleBursts");
    const em = c.get("ParticleEmitter");
    if (!b || !em) continue;
    const trail = c.get("ParticleTrail");
    const life = Math.ceil((em.lifetime + (trail ? trail.seconds : 0)) / engine.dt);
    parts.push({ id: c.id, bursts: b.bursts, life });
    for (const x of b.bursts) ticks = Math.max(ticks, x.tick + life);
    c.set("ParticleBursts", { bursts: [] });
  }
  const e: Effect = {
    name: self.name ?? "",
    count: p.count ?? 1,
    keep: p.keep ?? false,
    life: p.life ?? ticks * engine.dt,
    plays: 0,
    parts,
  };
  self.state.effect = e;
  if (p.play ?? true) play(self);
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "effect.play") play(self);
}

export function update(_self: Entity): void {}

/** Starts one play now: bursts, parts on, the event (and with it the sound). */
export function play(self: Entity): void {
  const e: Effect = self.state.effect;
  const now = engine.tick;
  for (const part of e.parts) {
    const c = engine.entity(part.id);
    if (!c) continue;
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
  e.plays += 1;
  self.state.effect = e;
  engine.emit("effect.played", { effect: e.name, plays: e.plays });
  if (!e.keep) engine.destroy(self, e.life);
}
