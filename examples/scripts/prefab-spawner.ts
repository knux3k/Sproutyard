// Places a copy of a prefab (a beacon: a post with a lamp on it) every quarter second at a
// random spot, and once twelve stand, removes the oldest copy with all of its entities.
// Shows engine.spawnPrefab with the scene's PrefabSet resource (decision 0346).
// Hooks and engine API: docs/ai/reference/marionette.d.ts.

const KEEP = 12;
const BEACON = "prefabs/beacon.prefab.json";

export function start(self: Entity): void {
  self.state.copies = [];
  self.state.placed = 0;
  engine.every(0.25, place);
}

export function place(self: Entity): void {
  const x = (engine.rand() - 0.5) * 8;
  const z = -2 - engine.rand() * 4;
  const options: { at: Transform; overrides?: Partial<Components> } = {
    at: { translation: { x, y: 0, z }, rotation: { x: 0, y: 0, z: 0, w: 1 }, scale: { x: 1, y: 1, z: 1 } },
  };
  // Every third beacon owns a red post.
  if (self.state.placed % 3 === 2) {
    options.overrides = { Material: { base_color: { r: 0.8, g: 0.15, b: 0.1, a: 1 }, metallic: 0, roughness: 0.6 } };
  }
  const root = engine.spawnPrefab(BEACON, options, "beacon");
  self.state.placed += 1;
  self.state.copies.push(root.id);
  if (self.state.copies.length > KEEP) {
    const oldest = self.state.copies.shift();
    for (const e of engine.query("PrefabLink")) {
      if (e.get("PrefabLink")!.root === oldest) engine.destroy(e);
    }
  }
}

export function update(self: Entity): void {}
