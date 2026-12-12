// Works the forest of examples/scatter-forest.scene.json (package WLD-17, decision 0581) for
// as long as the game runs. Every 4 seconds it points a ray from the camera into the trees
// and takes out the first tree it names, carries it 18 m to the side and plants it there; it
// plants a seedling in the clearing and fells the tree nearest the path to a stump. The
// forest's stage rules grow seedlings into trees and stumps back into seedlings, a slice of
// cells each tick, so the forest changes without an entity per tree.

const FOREST = 3;
const CYCLE = 240;

export function start(self: Entity): void {
  self.state.carried = 0;
  self.state.moved = 0;
}

export function update(self: Entity): void {
  const c = engine.tick % CYCLE;
  if (c === 10) {
    const hit = engine.scatterRay({ x: 0, y: 2.5, z: 24 }, { x: 0, y: -0.04, z: -1 }, 60, FOREST);
    if (hit && hit.stage === 0) {
      self.state.carried = engine.scatterTake(FOREST, hit.row).id;
    }
  }
  const id = self.state.carried;
  if (id !== 0 && c > 10 && c <= 100) {
    const e = engine.entity(id);
    const t = e ? e.get("Transform") : null;
    if (e && t) {
      // Lifted, carried 0.2 m a tick and set down.
      t.translation.x += 0.2;
      t.translation.y += c <= 55 ? 0.02 : -0.02;
      e.set("Transform", t);
    }
  }
  if (id !== 0 && c === 100) {
    engine.scatterPut(id);
    self.state.carried = 0;
    self.state.moved += 1;
  }
  if (c === 120) {
    engine.scatterPlant(FOREST, 0, { x: -6 + (self.state.moved % 6) * 2, y: 0, z: 14 }, { stage: 1, turnDegrees: 37, scale: 3.5 });
  }
  if (c === 150) {
    engine.scatterSetStage(FOREST, 2, { item: 0, stage: 0, near: [4, 6, 6] }, 1);
  }
}
