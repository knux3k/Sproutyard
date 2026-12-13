// Kit `interact`: a thing that reacts to being used by itself (a chest, a lever, a door). Tag
// it `usable`. Message `message` ("interact") flips `on`, counts `uses` and records event
// `usable.used` {by, on}; with `once` it is not offered again, with `hide` it switches itself
// off (a door that opens). Parameters in `self.state.usable`: `verb` ("use"), `message`
// ("interact"), `once` (false), `hide` (false), and optionally `lift` (where the highlight
// sits, else the interactor's). Any other script works too: give it state `usable` and
// handle the message.

function params(self: Entity): any {
  const p = self.state.usable ?? {};
  if (p.uses === undefined) {
    self.state.usable = {
      verb: p.verb ?? "use",
      message: p.message ?? "interact",
      once: p.once ?? false,
      hide: p.hide ?? false,
      enabled: p.enabled ?? true,
      on: p.on ?? false,
      uses: 0,
    };
    if (p.lift) self.state.usable.lift = p.lift;
  }
  return self.state.usable;
}

export function start(self: Entity): void {
  params(self);
}

export function onMessage(self: Entity, m: Message): void {
  const u = params(self);
  if (m.kind !== u.message || !u.enabled) return;
  u.on = !u.on;
  u.uses += 1;
  if (u.once) u.enabled = false;
  engine.emit("usable.used", { by: m.detail?.by ?? m.from, on: u.on });
  if (u.hide) self.setActive(false);
}

export function update(_self: Entity): void {}
