// Conductor of the field in the music-flow example (decisions 0503, 0504). The day piece
// carried on from the town; at tick 300 of the visit it cross-fades to the night piece on
// the next bar line. Back in the town the music there names other stems than the night
// piece, so it starts from its first bar.

export function update(self: Entity): void {
  if (!self.get("MusicBar")) return;
  const t = engine.tick % 1200;
  if (t === 900) self.patch("MusicBar", { crossfade_to: 2 });
  if (t === 1199) engine.setResource("SceneChange", { path: "town.scene.json" });
}
