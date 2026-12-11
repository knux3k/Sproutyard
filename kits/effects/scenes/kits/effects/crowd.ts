// Kit `effects` at scale (the cost of 100 users and a stability mode): 100 kept effects, the
// six kinds in turn on a 10 by 10 grid, each played again every half second by the message
// `effect.play`, a few in every tick.

const KINDS = ["hit_flash", "dust", "sparks", "smoke", "explosion", "sparkle"];
const EVERY = 30;

export function start(self: Entity): void {
  const ids: number[] = [];
  for (let i = 0; i < 100; i++) {
    const x = (i % 10) * 1.5 - 6.75;
    const z = Math.floor(i / 10) * 1.5 - 9;
    const at = { translation: { x, y: 0.5, z }, rotation: { x: 0, y: 0, z: 0, w: 1 }, scale: { x: 1, y: 1, z: 1 } };
    const e = engine.spawnPrefab(`kits/effects/${KINDS[i % KINDS.length]}.prefab.json`, {
      at,
      state: { effect: { keep: true, play: false } },
    });
    ids.push(e.id);
  }
  self.state.ids = ids;
}

export function update(self: Entity): void {
  const ids: number[] = self.state.ids;
  for (let i = 0; i < ids.length; i++) {
    if ((engine.tick + i) % EVERY === 0) engine.send(ids[i], "effect.play");
  }
}
