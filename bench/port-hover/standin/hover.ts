// Ported from unity/Hover.cs: spins the gem and bobs it up and down around where it was
// placed. Unity is left-handed, so its +Y spin turns the other way here (port_convert's
// Euler rule): the angle about +Y is negated.

const SPIN_DEGREES_PER_SECOND = 90;
const BOB_HEIGHT = 0.25;
const BOB_SPEED = 2;

export function start(self: Entity): void {
  self.state.baseY = self.get("Transform")!.translation.y;
  self.state.angle = 0;
}

export function update(self: Entity): void {
  const t = self.get("Transform");
  if (!t) return;
  self.state.angle -= ((SPIN_DEGREES_PER_SECOND * Math.PI) / 180) * engine.dt;
  const time = engine.tick * engine.dt;
  t.translation.y = self.state.baseY + Math.sin(time * BOB_SPEED) * BOB_HEIGHT;
  const half = self.state.angle / 2;
  t.rotation = { x: 0, y: Math.sin(half), z: 0, w: Math.cos(half) };
  self.set("Transform", t);
}
