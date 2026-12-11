// Kit `effects`: the contact sheet's play, so the proof replays. Each effect is spawned once
// on its pad, at a tick chosen so that all six show at tick 60, the reference image's tick.

const PLAYS: [number, string, number, number, number][] = [
  // tick, effect, x, y, z
  [10, "smoke", -2.6, 0.3, -1.6],
  [40, "dust", 0.0, 0.05, 1.4],
  [44, "explosion", 0.0, 0.6, -1.6],
  [46, "sparkle", 2.6, 0.5, -1.6],
  [48, "sparks", 2.6, 0.3, 1.4],
  [56, "hit_flash", -2.6, 0.6, 1.4],
];

export function update(_self: Entity): void {
  for (const [tick, name, x, y, z] of PLAYS) {
    if (engine.tick !== tick) continue;
    const at = { translation: { x, y, z }, rotation: { x: 0, y: 0, z: 0, w: 1 }, scale: { x: 1, y: 1, z: 1 } };
    engine.spawnPrefab(`kits/effects/${name}.prefab.json`, { at });
  }
}
