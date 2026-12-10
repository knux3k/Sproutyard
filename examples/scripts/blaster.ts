// Sets off a blast under the boxes of examples/wind.scene.json every four seconds
// (PHY-7, decision 0479): impulse falls off linearly and lifts a little.

export function start(self: Entity): void {
  engine.every(4, blast);
}

export function blast(self: Entity): void {
  const t = self.get("Transform");
  if (t) engine.blast(t.translation, 6, 150, { falloff: "linear", lift: 0.5 });
}

export function update(self: Entity): void {}
