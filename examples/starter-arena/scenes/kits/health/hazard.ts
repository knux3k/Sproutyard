// Kit `health`: a hazard (lava, spikes, a laser). It sends `damage` to each scripted
// entity touching it on first contact, then every `every_seconds` while the contact lasts.
// Works as a solid collider or a sensor. Parameters in `self.state.hazard`: `damage`
// (default 1), `every_seconds` (0.5, the health safe time), `tag` (only entities with this
// tag; "" any scripted entity, the default).

interface Hazard {
  damage: number;
  every_seconds: number;
  tag: string;
  /** Entities in contact, and the tick each is hit next. */
  touching: { id: number; next: number }[];
}

function get(self: Entity): Hazard {
  const p = self.state.hazard ?? {};
  if (p.touching === undefined) {
    self.state.hazard = {
      damage: p.damage ?? 1,
      every_seconds: p.every_seconds ?? 0.5,
      tag: p.tag ?? "",
      touching: [],
    };
  }
  return self.state.hazard;
}

function enter(self: Entity, other: Entity): void {
  const h = get(self);
  if (!other.has("Script") || (h.tag !== "" && !other.hasTag(h.tag))) return;
  if (!h.touching.some((t) => t.id === other.id)) h.touching.push({ id: other.id, next: engine.tick });
}

function leave(self: Entity, other: Entity): void {
  const h = get(self);
  h.touching = h.touching.filter((t) => t.id !== other.id);
}

export function start(self: Entity): void {
  get(self);
}

export function onCollisionEnter(self: Entity, other: Entity): void {
  enter(self, other);
}
export function onTriggerEnter(self: Entity, other: Entity): void {
  enter(self, other);
}
export function onCollisionExit(self: Entity, other: Entity): void {
  leave(self, other);
}
export function onTriggerExit(self: Entity, other: Entity): void {
  leave(self, other);
}

export function update(self: Entity): void {
  const h = get(self);
  if (h.touching.length === 0) return;
  const every = Math.max(1, Math.round(h.every_seconds / engine.dt));
  for (const t of h.touching) {
    if (engine.tick < t.next) continue;
    // A gone or switched-off target leaves the list, so it stays as small as the contacts.
    const e = engine.entity(t.id);
    if (e === null || !e.active) {
      t.next = -1;
      continue;
    }
    engine.send(e, "damage", { amount: h.damage });
    t.next = engine.tick + every;
  }
  if (h.touching.some((t) => t.next < 0)) h.touching = h.touching.filter((t) => t.next >= 0);
}
