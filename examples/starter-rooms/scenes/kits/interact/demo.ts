// Kit `interact`: the test scene's player. Walks along x by the action `move_x` at `speed`
// (3 m/s), then interacts (interact.ts). Parameters in `self.state.demo`: `speed`.
import * as interact from "./interact";

export function start(self: Entity): void {
  const p = self.state.demo ?? {};
  self.state.demo = { speed: p.speed ?? 3 };
  interact.init(self);
}

export function update(self: Entity): void {
  const dx = engine.action("move_x") * self.state.demo.speed * engine.dt;
  if (dx !== 0) {
    const t = self.get("Transform");
    if (t) self.patch("Transform", { translation: { x: t.translation.x + dx } });
  }
  interact.update(self);
}
