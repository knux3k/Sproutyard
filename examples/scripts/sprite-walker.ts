// Walks, stops to wave once, walks on: a three-second cycle of sprite clips (decision 0442).
// Used by examples/sprite-walk.scene.json; see `playSprite` in marionette.d.ts.
export function update(self: Entity): void {
  const t = engine.tick % 180;
  if (t === 60) self.playSprite("wave", { looping: false });
  if (t === 120) self.playSprite("walk", { looping: true });
}
