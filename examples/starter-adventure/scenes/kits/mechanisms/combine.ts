// Kit `mechanisms`: "all of these" and "any of these". Put it on any entity with the tag
// `mech`. It listens to the channels in `inputs` and sets the level of channel `out`: `mode`
// "all" is on when every input is on, "any" when at least one is, "none" when none is. A
// change records event `combine.changed` {out, on}. Parameters in `self.state.combine`:
// `inputs` ([]), `mode` ("all"), `out` ("out").
import { send, signal } from "./mech";

interface Combine {
  inputs: string[];
  mode: string;
  out: string;
  /** Last level heard on each input. */
  lv: { [channel: string]: boolean };
  on: boolean;
}

function params(self: Entity): Combine {
  const p = self.state.combine ?? {};
  if (p.on === undefined) {
    self.state.combine = { inputs: p.inputs ?? [], mode: p.mode ?? "all", out: p.out ?? "out", lv: {}, on: false };
  }
  return self.state.combine;
}

export function start(self: Entity): void {
  params(self);
}

export function onMessage(self: Entity, m: Message): void {
  const s = signal(m);
  const c = params(self);
  if (!s || !c.inputs.includes(s.channel)) return;
  c.lv[s.channel] = s.on;
  const n = c.inputs.filter((x) => c.lv[x] === true).length;
  const on = c.mode === "any" ? n > 0 : c.mode === "none" ? n === 0 : n === c.inputs.length && n > 0;
  if (on === c.on) return;
  c.on = on;
  engine.emit("combine.changed", { out: c.out, on });
  send(self, c.out, on);
}

export function update(_self: Entity): void {}
