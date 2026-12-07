// Director of both levels of the levels example (decisions 0348, 0349). Each level adds the
// shared HUD scene when it starts; each press of "collect" takes a coin and adds 10 to the
// score in game state, which outlives the scene change to the next level.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

export function start(self: Entity): void {
  engine.addScene("hud.scene.json", "hud");
}

export function update(self: Entity): void {
  if (!engine.justPressed("collect")) return;
  const coins = engine.tagged("coin");
  if (coins.length === 0) return;
  engine.destroy(coins[0]);
  const score: number = (engine.game.get("score") ?? 0) + 10;
  engine.game.set("score", score);
  engine.emit("coin", { score });
  if (coins.length > 1) return;
  const level: number = engine.game.get("level") ?? 1;
  if (level >= 2) {
    engine.game.set("won", true);
    engine.emit("won", { score });
    return;
  }
  engine.game.set("level", level + 1);
  engine.emit("level_done", { level });
  engine.setResource("SceneChange", { path: "level2.scene.json" });
}
