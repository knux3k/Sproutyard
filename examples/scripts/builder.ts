// Builds and knocks down the house of examples/structures.scene.json (package PHY-16,
// decision 0626), in a loop of eight seconds for as long as the game runs: the foundation
// stands at first, the frame goes up at tick 60, the walls at 120 and the roof at 180; at
// tick 300 a blow at the south-west corner breaks the post and the lowest wall planks
// there, the courses above fall by the support rule, and a blast throws the loose pieces
// out a tick later; at tick 480 the house starts again from its foundation. The scene's StructureLimits
// keep the loose pieces of many rounds from piling up.

const PERIOD = 480;

export function update(self: Entity): void {
  const t = engine.tick % PERIOD;
  const s = self.get("Structure")!;
  const stage = t < 60 ? 0 : t < 120 ? 1 : t < 180 ? 2 : 3;
  if (s.stage !== stage) self.set("Structure", { ...s, stage });
  if (t === 300) engine.structureBreak(self, { at: { x: -2.85, y: 0.5, z: 2.35 }, radius: 0.6, strength: 10 });
  // The loose pieces are bodies from this tick's step on, so the blast waits one tick.
  if (t === 301) engine.blast({ x: -1.5, y: 1.5, z: 1.5 }, 4, 1500, { falloff: "flat", lift: 0.3 });
}
