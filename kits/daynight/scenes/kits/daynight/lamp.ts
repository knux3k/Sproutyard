// Kit `daynight`: a lamp (an entity with a `PointLight`) that is lit from `on` to `off` o'clock
// and dark otherwise. Parameters in `self.state.lamp` (ScriptInit): `on` (18.5), `off` (5.5),
// `intensity` (the light's own value at the start). It writes the light only when it switches.
export function start(self: Entity): void {
  const p = self.state.lamp ?? {};
  const light = self.get("PointLight");
  self.state.lamp = {
    on: p.on ?? 18.5,
    off: p.off ?? 5.5,
    intensity: p.intensity ?? (light ? light.intensity : 10),
    lit: p.lit ?? -1,
  };
}

export function update(self: Entity): void {
  const l = self.state.lamp;
  const t = engine.resource("TimeOfDay");
  if (!l || !t) return;
  const h = t.hours;
  const lit = l.on <= l.off ? (h >= l.on && h < l.off) : (h >= l.on || h < l.off);
  const v = lit ? 1 : 0;
  if (v === l.lit) return;
  l.lit = v;
  self.patch("PointLight", { intensity: lit ? l.intensity : 0 });
  engine.emit(lit ? "daynight.lamp_on" : "daynight.lamp_off", { hour: h });
}
