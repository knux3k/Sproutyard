import { bump } from "./helper.ts";

export function update(self: Entity): void {
  engine.log(bump(self, 1));
}
