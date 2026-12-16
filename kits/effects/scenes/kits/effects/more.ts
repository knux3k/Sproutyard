// Kit `effects`: the second contact sheet's play (fire, rain, snow, heal), so the proof replays.
// The three streams start on the first tick and are full (thickened in over `fade`, 1 s) by
// tick 300, the reference image's tick: a rate emitter fills from the scene's start, so the
// snow needs its 4.5 s life to reach the ground. The heal is spawned so both its rings show
// then. After the picture: the fire is stopped by message, the snow stops itself (`life` 7 s)
// and the rain is kept, stopped and played again, so the follow-on test sees every way a
// stream ends.

const AT = (x: number, y: number) => ({
  translation: { x, y, z: 0 },
  rotation: { x: 0, y: 0, z: 0, w: 1 },
  scale: { x: 1, y: 1, z: 1 },
});

export function start(self: Entity): void {
  const fire = engine.spawnPrefab("kits/effects/fire.prefab.json", { at: AT(-5.1, 0) });
  const rain = engine.spawnPrefab("kits/effects/rain.prefab.json", {
    at: AT(-1.7, 0),
    state: { effect: { keep: true } },
  });
  const snow = engine.spawnPrefab("kits/effects/snow.prefab.json", {
    at: AT(1.7, 0),
    state: { effect: { life: 7 } },
  });
  self.state.ids = { fire: fire.id, rain: rain.id, snow: snow.id };
}

export function update(self: Entity): void {
  const ids = self.state.ids;
  if (engine.tick === 288) engine.spawnPrefab("kits/effects/heal.prefab.json", { at: AT(5.1, 0.05) });
  if (engine.tick === 330) engine.send(ids.fire, "effect.stop");
  if (engine.tick === 340) engine.send(ids.rain, "effect.stop");
  // Played again half way through thinning out: it thickens again from there.
  if (engine.tick === 370) engine.send(ids.rain, "effect.play");
}
