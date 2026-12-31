// What the water does to the yard: plants that drink and flower, trees that wake, moss.
// It works on one tick in six and leaves its state alone on the others.
import { BEDS, SIZE } from "./yard";

const STEP = 6;
const GROW = 7; // seconds of damp ground from seed to flower
const SOAK = 0.45; // how fast a plant grows when only its bed is wet, not its own foot
const PARTS = 3; // each plant is looked at every third step
const CELLS = 26; // moss cells a side
const SCAN = 34; // moss cells looked at a step
export const NEED = 6; // flowers that wake a tree
export const CROWNS = [
  { r: 1.0, g: 0.16, b: 0.2, a: 1 }, { r: 1.0, g: 0.87, b: 0.66, a: 1 }, { r: 0.3, g: 0.16, b: 0.85, a: 1 },
  { r: 1.0, g: 0.33, b: 0.04, a: 1 }, { r: 1.0, g: 0.32, b: 0.55, a: 1 },
];
const one = { x: 1, y: 1, z: 1 };
const turn = (a: number) => ({ x: 0, y: Math.sin(a / 2), z: 0, w: Math.cos(a / 2) });
const same = (s: number) => ({ x: s, y: s, z: s });

type Plant = { x: number; z: number; k: number; b: number; g: number; d: number; s: number; e: number };

function put(x: number, z: number, asset: string, scale: number, yaw: number): number {
  return engine.spawn({
    Transform: { translation: { x, y: engine.groundHeight(x, z), z }, rotation: turn(yaw), scale: same(scale) },
    Model: { asset },
  }).id;
}

export function start(self: Entity): void {
  const plants: Plant[] = [], crowns: number[] = [];
  BEDS.forEach(([bx, bz], b) => {
    for (let i = 0; i < 8; i++) {
      const a = i * 0.785 + b, r = i % 2 ? 1.32 : 0.85, x = bx + r * Math.cos(a), z = bz + r * Math.sin(a);
      plants.push({ x, z, k: b, b, g: 0, d: 0, s: 0, e: put(x, z, "../assets/models/withered.glb", 1.25, a * 3) });
    }
    put(bx, bz, "../assets/models/tree.glb", 1, b * 1.7);
    const crown = engine.spawn({
      Transform: { translation: { x: bx, y: engine.groundHeight(bx, bz), z: bz }, rotation: turn(b), scale: one },
      Model: { asset: "../assets/models/crown.glb" },
      Material: { base_color: CROWNS[b], metallic: 0, roughness: 0.9 },
    }, `crown${b}`);
    crown.setActive(false);
    crowns.push(crown.id);
  });
  self.state = { plants, crowns, awake: [0, 0, 0, 0, 0], wet: [0, 0, 0, 0, 0], flowers: 0, moss: "0".repeat(CELLS * CELLS), tufts: 0, n: 0 };
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "evening") self.state.over = 1;
  if (m.kind !== "seed") return;
  const { x, z, who } = m.detail as { x: number; z: number; who: number };
  if (self.state.plants.some((p: Plant) => Math.hypot(p.x - x, p.z - z) < 0.4)) return;
  self.state.plants.push({ x, z, k: who % 5, b: -1, g: 0.03, d: 0, s: 1, e: put(x, z, "../assets/models/sprout.glb", 0.7, x * 7) });
}

function dress(p: Plant, stage: number): void {
  p.s = stage;
  const e = engine.entity(p.e);
  if (!e) return;
  e.set("Model", { asset: stage === 0 ? "../assets/models/withered.glb" : stage === 1 ? "../assets/models/sprout.glb" : `../assets/models/flower${p.k}.glb` });
  if (stage === 2) {
    for (const axis of ["x", "y", "z"]) engine.tween(e, `Transform.scale.${axis}`, 1.5, 0.7, { from: 0.3, ease: "BackOut" });
    engine.playSound("../assets/sfx/bloom.wav", { volume: 0.35, pitch: 1 + (p.k * 2 + (p.e % 3)) * 0.09 });
  } else {
    e.patch("Transform", { scale: same(stage ? 0.8 : 1.25) });
  }
}

/** Whether water stands anywhere in a bed: its soil soaks it up, and every root there drinks. */
function soaked(b: number): boolean {
  const [bx, bz] = BEDS[b];
  for (let i = 0; i < 9; i++) {
    const r = i === 8 ? 0 : i % 2 ? 1.25 : 0.7, x = bx + r * Math.cos(i * 0.785), z = bz + r * Math.sin(i * 0.785);
    if (engine.fluidDepth(x, z) > 0.01) return true;
  }
  return false;
}

export function update(self: Entity): void {
  if (engine.tick % STEP !== 0) return;
  const s = self.state, plants = s.plants as Plant[];
  if (s.over) return; // what the day's end counted stays as it was
  s.n++;
  let changed = false;
  const bed = s.n % BEDS.length; // one bed a step
  s.wet[bed] = soaked(bed) ? 1 : 0;
  for (let i = s.n % PARTS; i < plants.length; i += PARTS) {
    const p = plants[i], deep = engine.fluidDepth(p.x, p.z);
    if (p.s < 2) {
      let damp = deep;
      for (const [dx, dz] of [[0.45, 0], [-0.45, 0], [0, 0.45], [0, -0.45]]) damp = Math.max(damp, engine.fluidDepth(p.x + dx, p.z + dz));
      const pace = damp > 0.008 ? 1 : p.b >= 0 && s.wet[p.b] ? SOAK : 0;
      p.g += (pace * STEP * PARTS) / 60 / GROW;
      if (p.s === 0 && p.g > 0.25) {
        dress(p, 1);
        engine.groundEdit({ mode: "paint", x: p.x, z: p.z, radius: 0.9, amount: 220, layer: 1 });
      }
      if (p.s === 1 && p.g >= 1) { dress(p, 2); changed = true; }
    }
    // Water over a plant's head for three seconds drowns it.
    p.d = deep > 0.34 ? p.d + (STEP * PARTS) / 60 : 0;
    if (p.d > 3 && p.s > 0) { p.g = 0; p.d = 0; if (p.s === 2) changed = true; dress(p, 0); }
    const e = engine.entity(p.e), y = engine.groundHeight(p.x, p.z);
    if (e && Math.abs((e.get("Transform")?.translation.y ?? y) - y) > 0.01) e.patch("Transform", { translation: { y } });
  }
  if (changed) {
    s.flowers = plants.filter((p) => p.s === 2).length;
    BEDS.forEach(([bx, bz], b) => {
      if (s.awake[b] || plants.filter((p) => p.b === b && p.s === 2).length < NEED) return;
      s.awake[b] = 1;
      const crown = engine.entity(s.crowns[b]);
      if (!crown) return;
      crown.setActive(true);
      for (const axis of ["x", "y", "z"]) engine.tween(crown, `Transform.scale.${axis}`, 1, 1.6, { from: 0.05, ease: "BackOut" });
      engine.playSound("../assets/sfx/tree.wav", { volume: 0.8 });
      const c = CROWNS[b];
      engine.spawn({
        Transform: { translation: { x: bx, y: engine.groundHeight(bx, bz) + 2.4, z: bz }, rotation: turn(0), scale: one },
        ParticleEmitter: { image: "builtin:circle", rate: 7, lifetime: 3.2, radius: 1, speed: 0.25, spread_degrees: 180, gravity: 0.35, start_size: 0.11, end_size: 0.08, start_color: { ...c, a: 1 }, end_color: { ...c, a: 0 }, blend: "Alpha", seed: b },
      });
      engine.emit("tree_awake", { bed: b });
    });
  }
  // Moss follows the water and stays.
  const size = SIZE / CELLS, moss = (s.moss as string).split("");
  let grew = false;
  for (let i = 0; i < SCAN; i++) {
    const c = ((s.n * SCAN + i) * 7) % (CELLS * CELLS);
    if (moss[c] === "1") continue;
    const x = ((c % CELLS) + 0.5) * size, z = (Math.floor(c / CELLS) + 0.5) * size;
    if (engine.fluidDepth(x, z) < 0.006) continue;
    moss[c] = "1";
    grew = true;
    engine.groundEdit({ mode: "paint", x, z, radius: 1.5, amount: 255, layer: 1 });
    if (s.tufts < 130) {
      const a = c * 2.4, gx = x + 0.75 * Math.cos(a), gz = z + 0.75 * Math.sin(a);
      if (gx > 0.4 && gz > 0.4 && gx < SIZE - 0.4 && gz < SIZE - 0.4 && engine.fluidDepth(gx, gz) < 0.02) { put(gx, gz, "../assets/models/grass.glb", 1.1 + (c % 5) * 0.14, a); s.tufts++; }
    }
  }
  if (grew) s.moss = moss.join("");
}
