// The shared HUD of the levels example: an added scene (tag "hud") whose text shows the
// level and score from game state, which every level writes.

export function update(self: Entity): void {
  const level: number = engine.game.get("level") ?? 1;
  const score: number = engine.game.get("score") ?? 0;
  const done: boolean = engine.game.get("won") === true;
  const text = done ? `Won  Score ${score}` : `Level ${level}  Score ${score}`;
  const ui = self.get("UiText");
  if (ui && ui.text !== text) self.patch("UiText", { text });
}
