// Saves at tick 10, wanders on, and at tick 30 loads that save once (decision 0755): the
// web build's saves must give the native hash. `state.loaded` counts the load answers, so
// the second pass through tick 30 does not load again.
export function start(self: Entity): void {
  self.state.walked = 0;
  self.state.loaded = 0;
}

export function update(self: Entity): void {
  const s = self.state;
  s.walked += engine.rand();
  if (engine.action("save.load") > 0) s.loaded += 1;
  if (engine.tick === 10) engine.save("checkpoint", "Gate");
  if (engine.tick === 30 && s.loaded === 0) engine.load("checkpoint");
  self.state = s;
}
