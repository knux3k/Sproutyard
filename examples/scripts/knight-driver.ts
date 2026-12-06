// Drives examples/knight.animgraph.json from parameters alone: idle, walk, run, a jump that
// falls and lands, a cheer on the upper body while running, then idle again. The graph
// picks every clip and fade; this script never names one. Used by
// examples/knight-graph.scene.json and its test.
export function update(self: Entity): void {
  switch (engine.tick) {
    case 60: self.setParam("speed", 1.5); break;
    case 120: self.setParam("speed", 4); break;
    case 180: self.trigger("jump"); break;
    case 186: self.setParam("grounded", false); break;
    case 260: self.setParam("grounded", true); break;
    case 330: self.trigger("cheer"); break;
    case 380: self.setParam("speed", 0); break;
  }
}
