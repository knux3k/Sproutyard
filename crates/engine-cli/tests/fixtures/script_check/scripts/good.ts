import { double } from "./helper";

export function update(self: Entity): void {
  const t = self.get("Transform");
  if (t) self.set("Transform", t);
  engine.query("Collider");
  engine.resource("SceneChange");
  const seen = new Map<string, number>();
  seen.set("key", double(engine.tick));
}
