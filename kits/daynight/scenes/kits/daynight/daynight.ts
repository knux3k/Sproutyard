// Kit `daynight` (KIT-17): events at set hours of the `TimeOfDay` clock (REN-8). Import it into
// the script of one entity (tag it `daynight`):
//
//   import * as dn from "../kits/daynight/daynight";   // path relative to your script
//   export function start(self: Entity) { dn.init(self); }
//   export function onMessage(self: Entity, m: Message) { dn.onMessage(self, m); }
//   export function update(self: Entity) { dn.update(self); }
//
// or use `clock.ts` as the whole script. The clock itself is the `TimeOfDay` resource (hours,
// day length, latitude): it is saved and hashed with the scene and it turns and colours the
// sun. This kit adds named hours and the day count. Parameters are the starting fields of
// `self.state.daynight`; all of its state lives there, so saves and replays see it.

export interface Mark {
  hour: number;
  name: string;
}

export interface DayNight {
  /** Named hours; event `daynight.<name>` the moment the clock passes one. */
  marks: Mark[];
  /** Hour at the end of the last tick, to see what was passed. */
  last: number;
  /** Whole days passed since the start (event `daynight.day` at midnight). */
  day: number;
  /** Name of the latest mark passed (wraps over midnight). */
  phase: string;
}

const DEFAULT_MARKS: Mark[] = [
  { hour: 6, name: "dawn" },
  { hour: 12, name: "noon" },
  { hour: 18, name: "dusk" },
  { hour: 21, name: "night" },
];

function hoursNow(): number | undefined {
  const t = engine.resource("TimeOfDay");
  return t ? t.hours : undefined;
}

/** Name of the latest mark at or before `hours`; before the first it is the last one (the
 *  night goes on over midnight). */
export function phaseAt(marks: Mark[], hours: number): string {
  let best = "";
  let bestAt = -1;
  let lastName = "";
  let lastAt = -1;
  for (const m of marks) {
    if (m.hour <= hours && m.hour > bestAt) { best = m.name; bestAt = m.hour; }
    if (m.hour > lastAt) { lastName = m.name; lastAt = m.hour; }
  }
  return bestAt >= 0 ? best : lastName;
}

/** Fills the missing fields of `self.state.daynight`. */
export function init(self: Entity): DayNight {
  const p = self.state.daynight ?? {};
  const marks: Mark[] = (p.marks ?? DEFAULT_MARKS).slice().sort((a: Mark, b: Mark) => a.hour - b.hour);
  const h = hoursNow() ?? 0;
  const d: DayNight = {
    marks,
    last: p.last ?? h,
    day: p.day ?? 0,
    phase: p.phase ?? phaseAt(marks, h),
  };
  self.state.daynight = d;
  return d;
}

function get(self: Entity): DayNight {
  const d = self.state.daynight;
  return d && Array.isArray(d.marks) ? d : init(self);
}

/** Hours from `a` forward to `b`, 0 up to (not including) 24. */
function forward(a: number, b: number): number {
  const d = b - a;
  return d - 24 * Math.floor(d / 24);
}

/** Messages `set_hour {hours}` (jump, no events for the hours skipped) and
 *  `set_day_length {seconds}` (0 stops the clock). Returns true when it took the message. */
export function onMessage(self: Entity, m: Message): boolean {
  const d = get(self);
  const t = engine.resource("TimeOfDay");
  if (!t) return false;
  if (m.kind === "set_hour") {
    const h = Number(m.detail?.hours);
    if (!Number.isFinite(h)) return true;
    engine.setResource("TimeOfDay", { ...t, hours: h });
    const now = engine.resource("TimeOfDay")!.hours;
    d.last = now;
    d.phase = phaseAt(d.marks, now);
    return true;
  }
  if (m.kind === "set_day_length") {
    const s = Number(m.detail?.seconds);
    if (Number.isFinite(s) && s >= 0) engine.setResource("TimeOfDay", { ...t, day_length_seconds: s });
    return true;
  }
  return false;
}

/** Call every tick: emits an event for each mark the clock passed since the last call. */
export function update(self: Entity): void {
  const d = get(self);
  const h = hoursNow();
  if (h === undefined) return;
  const moved = forward(d.last, h);
  // More than half a day in one tick is a jump made by the game, not time passing.
  if (moved > 0 && moved < 12) {
    for (const m of d.marks) {
      const at = forward(d.last, m.hour);
      if (at > 0 && at <= moved) {
        d.phase = m.name;
        engine.emit("daynight." + m.name, { hour: m.hour, day: d.day });
      }
    }
    if (h < d.last) {
      d.day += 1;
      engine.emit("daynight.day", { day: d.day });
    }
  } else if (moved !== 0) {
    d.phase = phaseAt(d.marks, h);
  }
  d.last = h;
}
