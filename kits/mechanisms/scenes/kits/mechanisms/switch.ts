// Kit `mechanisms`: a switch or pressure plate. Put it on an entity with a `Collider` (a
// sensor for a plate) and the tag `mech`. An entity with tag `tag` entering it acts by `mode`:
//   plate  on while anything tagged is inside, off when the last leaves;
//   toggle each entry flips it;   button  each entry sets it on and it stays.
// Messages `switch_set` {on} and `switch_toggle` drive it from a script (a lever, a timer).
// Parameters in `self.state.switch`: `channel` ("a"), `mode` ("plate"), `tag` ("player").
// A change sends the level on `channel` and records event `switch.changed` {channel, on}.
import { send } from "./mech";

function params(self: Entity): { channel: string; mode: string; tag: string; n: number; on: boolean } {
  const p = self.state.switch ?? {};
  if (p.on === undefined) {
    self.state.switch = { channel: p.channel ?? "a", mode: p.mode ?? "plate", tag: p.tag ?? "player", n: 0, on: false };
  }
  return self.state.switch;
}

function set(self: Entity, on: boolean): void {
  const s = params(self);
  if (s.on === on) return;
  s.on = on;
  engine.emit("switch.changed", { channel: s.channel, on });
  send(self, s.channel, on);
}

function counts(s: { tag: string }, other: Entity): boolean {
  return s.tag === "" || other.hasTag(s.tag);
}

export function start(self: Entity): void {
  params(self);
}

export function onTriggerEnter(self: Entity, other: Entity): void {
  const s = params(self);
  if (!counts(s, other)) return;
  s.n += 1;
  if (s.mode === "plate") set(self, true);
  else if (s.mode === "toggle") set(self, !s.on);
  else set(self, true);
}

export function onTriggerExit(self: Entity, other: Entity): void {
  const s = params(self);
  if (!counts(s, other)) return;
  s.n = Math.max(0, s.n - 1);
  if (s.mode === "plate" && s.n === 0) set(self, false);
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "switch_set") set(self, m.detail?.on === true);
  else if (m.kind === "switch_toggle") set(self, !params(self).on);
}

export function update(_self: Entity): void {}
