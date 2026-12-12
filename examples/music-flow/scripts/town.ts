// Conductor of the town in the music-flow example (decisions 0503, 0504). The music has
// MusicCues, so what it asks for lands on the beat or the bar line, not at once: a new
// section every 200 ticks, a stinger every 90. After 600 ticks the game moves to the field,
// whose first piece names the same stems: the music goes on without a gap.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

const SECTIONS = ["calm", "walk", "chase"];

export function update(self: Entity): void {
  if (!self.get("MusicBar")) return;
  const t = engine.tick % 1200;
  if (t % 200 === 100) self.patch("MusicBar", { next: SECTIONS[Math.floor(t / 200) % 3] });
  if (t % 90 === 45) self.patch("MusicBar", { stinger: "hit" });
  if (t === 599) engine.setResource("SceneChange", { path: "field.scene.json" });
}
